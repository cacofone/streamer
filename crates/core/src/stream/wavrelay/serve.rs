//! The listener: what a renderer's request is answered with, and how the hand-over between two
//! requests goes.

use super::*;

pub(super) async fn accept(listener: TcpListener, shared: Arc<Shared>) {
    // the connections are tasks of this set: they end when this task is aborted
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((socket, peer)) = accepted else { continue };
                let shared = Arc::clone(&shared);
                connections.spawn(async move {
                    if let Err(error) = serve(socket, &shared).await {
                        tracing::debug!(%peer, %error, "relay: a connection ended");
                    }
                });
            }
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
        }
    }
}

pub(super) struct OpenGuard<'a>(&'a Shared);

impl<'a> OpenGuard<'a> {
    fn new(shared: &'a Shared) -> OpenGuard<'a> {
        shared.open.fetch_add(1, Ordering::SeqCst);
        OpenGuard(shared)
    }
}

impl Drop for OpenGuard<'_> {
    fn drop(&mut self) {
        self.0.open.fetch_sub(1, Ordering::SeqCst);
        self.0.switched_notify.notify_waiters();
    }
}

pub(super) async fn read_request(socket: &mut TcpStream) -> Result<String, StreamError> {
    let mut data = Vec::new();
    let mut buffer = [0u8; 1024];
    while !data.windows(4).any(|w| w == b"\r\n\r\n") {
        if data.len() > MAX_REQUEST {
            return Err(StreamError::Protocol("request too large".into()));
        }
        let n = socket
            .read(&mut buffer)
            .await
            .map_err(|e| StreamError::Io(e.kind().to_string()))?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buffer[..n]);
    }
    Ok(String::from_utf8_lossy(&data).into_owned())
}

pub(super) async fn serve(mut socket: TcpStream, shared: &Shared) -> Result<(), StreamError> {
    let io = |e: std::io::Error| StreamError::Io(e.kind().to_string());
    let request = tokio::time::timeout(REQUEST_TIMEOUT, read_request(&mut socket))
        .await
        .map_err(|_| StreamError::Timeout)??;
    let mut words = request.lines().next().unwrap_or("").split_whitespace();
    let (method, target) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    // a query (`?start=2`) only makes the address new to the renderer
    let path = target.split('?').next().unwrap_or("");
    if path != STREAM_PATH {
        socket
            .write_all(b"HTTP/1.0 404 Not Found\r\nConnection: close\r\n\r\n")
            .await
            .map_err(io)?;
        return Ok(());
    }
    // A range request (`bytes=0-`) is answered as a plain one: the stream has no length.
    let headers = format!(
        "HTTP/1.0 200 OK\r\nContent-Type: {}\r\nCache-Control: no-cache\r\nAccept-Ranges: none\r\ntransferMode.dlna.org: Streaming\r\ncontentFeatures.dlna.org: DLNA.ORG_OP=00;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=01700000000000000000000000000000\r\nConnection: close\r\n\r\n",
        shared.options.mime
    );
    match method {
        "HEAD" => socket.write_all(headers.as_bytes()).await.map_err(io),
        "GET" => {
            let asked = request.lines().skip(1).collect::<Vec<_>>().join(" | ");
            tracing::debug!(headers = %asked, "relay: a request from the renderer");
            // an address that was handed over as the next stream: asked for at once by a renderer
            // that gets ready early, and let in when the stream that plays has ended
            let next = query_number(target, "next").or_else(|| announced_next(shared));
            // a request that comes after the connection it follows has ended is its successor
            // all the same (the flag is always taken, so that it cannot go stale)
            let after_end = take_successor(shared);
            let mut successor = next.is_some() || after_end;
            if !successor && drop_moot_handoff(shared) {
                // The renderer asked for the stream again, with nothing playing, while a
                // hand-off was announced: it took up the stream again by itself, and the
                // connection it had was not ended by us. It goes on from where that one was.
                successor = true;
            }
            if let Some(number) = next
                && !wait_for_turn(shared, number).await
            {
                tracing::debug!(number, "relay: the next stream was not wanted any more");
                return socket
                    .write_all(b"HTTP/1.0 410 Gone\r\nConnection: close\r\n\r\n")
                    .await
                    .map_err(io);
            }
            let _open = OpenGuard::new(shared);
            socket.write_all(headers.as_bytes()).await.map_err(io)?;
            stream(&mut socket, shared, successor).await
        }
        _ => socket
            .write_all(b"HTTP/1.0 405 Method Not Allowed\r\nConnection: close\r\n\r\n")
            .await
            .map_err(io),
    }
}

/// The hand-off that a request for the stream is the next stream of: one is announced and a
/// connection is still playing, so this request can only be for what comes after it.
pub(super) fn announced_next(shared: &Shared) -> Option<u64> {
    if shared.open.load(Ordering::SeqCst) == 0 {
        return None;
    }
    lock(&shared.handoff).as_ref().map(|h| h.number)
}

/// Gives up an announced hand-off that a renderer made moot by asking for the stream again on
/// its own. Says whether there was one.
pub(super) fn drop_moot_handoff(shared: &Shared) -> bool {
    let Some(handoff) = lock(&shared.handoff).take() else {
        return false;
    };
    tracing::debug!(
        number = handoff.number,
        "relay: the renderer asked for the stream again by itself: the hand-off is dropped"
    );
    shared.handoffs_dropped.fetch_add(1, Ordering::SeqCst);
    shared.handoff_notify.notify_waiters();
    true
}

/// How long after a connection ended at a hand-off a request still counts as its successor.
pub(super) const SUCCESSOR_WITHIN: Duration = Duration::from_secs(10);

/// Whether this request is the successor of a connection that ended where a hand-off said.
/// Only the first request after it is.
pub(super) fn take_successor(shared: &Shared) -> bool {
    lock(&shared.successor_of)
        .take()
        .is_some_and(|ended| ended.elapsed() < SUCCESSOR_WITHIN)
}

pub(super) fn query_number(target: &str, name: &str) -> Option<u64> {
    let query = target.split_once('?')?.1;
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
        .and_then(|value| value.parse().ok())
}

/// Waits until the hand-off `number` has happened. `false` when it was replaced or given up, or
/// the wait is too long.
pub(super) async fn wait_for_turn(shared: &Shared, number: u64) -> bool {
    let wait = async {
        loop {
            let changed = shared.handoff_notify.notified();
            if shared.handoffs_done.load(Ordering::SeqCst) >= number {
                return true;
            }
            let pending = lock(&shared.handoff).as_ref().map(|h| h.number);
            if pending != Some(number) {
                return false;
            }
            changed.await;
        }
    };
    tokio::time::timeout(NEXT_STREAM_WAIT, wait)
        .await
        .unwrap_or(false)
}

/// Ends this connection where a hand-off says, and lets the renderer's next one in.
pub(super) async fn end_for_handoff(socket: &mut TcpStream, shared: &Shared, number: u64) {
    shared
        .handoff_frames
        .store(shared.sent_frames.load(Ordering::SeqCst), Ordering::SeqCst);
    // the renderer sees the end of the stream before it is let in at the next address
    let _ = socket.shutdown().await;
    *lock(&shared.handoff) = None;
    *lock(&shared.successor_of) = Some(Instant::now());
    shared.handoffs_done.store(number, Ordering::SeqCst);
    shared.handoff_notify.notify_waiters();
    shared.switched_notify.notify_waiters();
    tracing::debug!(
        number,
        "relay: this connection ended where the hand-off said"
    );
}

/// Resolves when the other end closes the connection. A renderer sends nothing after its
/// request, so anything that is read is ignored.
pub(super) async fn peer_closed(socket: &TcpStream) {
    let mut scratch = [0u8; 64];
    loop {
        if socket.readable().await.is_err() {
            return;
        }
        match socket.try_read(&mut scratch) {
            // closed, or broken
            Ok(0) => return,
            Err(error) if error.kind() != std::io::ErrorKind::WouldBlock => return,
            // something that was sent anyway, or nothing to read after all
            _ => {}
        }
    }
}
