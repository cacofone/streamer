//! The one stream address a renderer is ever given: an endless WAV that this program fills.
//!
//! `PcmRelay` serves `/stream.wav` on a fixed port. A renderer that connects gets a WAV
//! header and then samples, for as long as it keeps the connection open. Which station the
//! samples come from is the relay's business: `PcmRelay::splice` points every connection at a
//! new [`Live`] source at the next block boundary, on the same connection, with the same format.
//! The renderer is never told.
//!
//! The relay counts what it has sent on the current connection, so that what the renderer
//! reports as its position can be set against it (see [`super::lag`]).

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::Notify;
use tokio::task::{JoinHandle, JoinSet};

use super::StreamError;
use super::live::{Live, LiveStatus};
use super::pcm::OutputFormat;
use super::tags::TrackInfo;

/// The port tried first, so that the address is the same after a restart.
pub(crate) const DEFAULT_PORT: u16 = 49173;
/// The path of the stream.
pub(crate) const STREAM_PATH: &str = "/stream.wav";

/// How long a renderer that asks for its next stream early is kept waiting for it.
const NEXT_STREAM_WAIT: Duration = Duration::from_secs(40);
const MAX_REQUEST: usize = 8 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// How often a connection looks up from waiting for audio.
const POLL: Duration = Duration::from_millis(250);

/// How the relay behaves; the defaults are for real use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelayOptions {
    /// The port tried first (`0` takes any free one). Another is taken when it is in use.
    pub port: u16,
    /// How long the station may give nothing before the renderer is sent silence.
    pub silence_after: Duration,
    /// How long a new connection waits for the buffer to fill before it starts anyway.
    pub ready_limit: Duration,
    /// The MIME type the stream is served as: `audio/wav`, or `audio/x-wav` for a renderer that
    /// lists only that one (some televisions).
    pub mime: &'static str,
}

impl Default for RelayOptions {
    fn default() -> RelayOptions {
        RelayOptions {
            port: DEFAULT_PORT,
            silence_after: Duration::from_secs(2),
            ready_limit: Duration::from_secs(15),
            mime: "audio/wav",
        }
    }
}

/// Where the connection that plays ends, when the renderer has been told the address of the
/// next one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Cut {
    /// At the next block, which is where a splice goes over to another station.
    Now,
    /// Where this song begins: the first block that carries it is the first of the next
    /// connection.
    Track(TrackInfo),
}

#[derive(Debug, Clone)]
struct Handoff {
    number: u64,
    cut: Cut,
}

struct Slot {
    live: Arc<Live>,
    generation: u64,
}

struct Shared {
    /// What the newest connection is sent in: a station comes in its own format.
    format: Mutex<OutputFormat>,
    options: RelayOptions,
    slot: Mutex<Slot>,
    generation: AtomicU64,
    /// The newest generation that a connection has switched to.
    switched: AtomicU64,
    /// The generation whose buffer a connection has started to read: a buffer that was read
    /// from before, and then waited, holds old audio.
    started: AtomicU64,
    switched_notify: Notify,
    /// Frames sent on the newest connection, silence included.
    sent_frames: AtomicU64,
    /// Frames the newest connection had sent when it last switched to another source.
    splice_frames: AtomicU64,
    /// Frames the connection had sent when it ended where a hand-off said.
    handoff_frames: AtomicU64,
    connections: AtomicU64,
    open: AtomicU64,
    /// Where in the stream (nanoseconds of audio sent) each song began, oldest first; `None`
    /// where a station named none.
    tracks: Mutex<Vec<(u64, Option<TrackInfo>)>>,
    silent: AtomicU64,
    /// The hand-off that the renderer has been told about and that has not happened yet.
    handoff: Mutex<Option<Handoff>>,
    /// The number of the newest hand-off that was announced.
    handoff_counter: AtomicU64,
    /// The newest hand-off whose connection has ended: the renderer's next one may start.
    handoffs_done: AtomicU64,
    handoff_notify: Notify,
    /// Nanoseconds of audio sent since the stream began, over the connections that take over
    /// from each other (which may be of other formats, so it is not counted in frames).
    timeline_nanos: AtomicU64,
    /// Whether the newest connection took over from another.
    continued: AtomicBool,
    /// When a connection last ended where a hand-off said: the renderer's next request is the
    /// successor of that connection, if it comes soon.
    successor_of: Mutex<Option<Instant>>,
    /// How many announced hand-offs were given up because the renderer asked for the stream
    /// again on its own, which made them moot.
    handoffs_dropped: AtomicU64,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn format(&self) -> OutputFormat {
        *lock(&self.format)
    }

    fn snapshot(&self) -> (Arc<Live>, u64) {
        let slot = lock(&self.slot);
        (Arc::clone(&slot.live), slot.generation)
    }
}

/// What a splice did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spliced {
    /// How much audio the connection had sent, in all, when the new station began.
    pub sent: Duration,
    /// When that was.
    pub at: Instant,
}

/// A view of what the relay has sent, to hold on to while the relay is somewhere else.
#[derive(Clone)]
pub(crate) struct Meter(Arc<Shared>);

impl Meter {
    /// How much audio has been sent on the newest connection, silence included.
    pub(crate) fn sent(&self) -> Duration {
        let frames = self.0.sent_frames.load(Ordering::Relaxed);
        Duration::from_secs_f64(frames as f64 / f64::from(self.0.format().rate))
    }

    /// How many times a renderer has connected.
    pub(crate) fn connections(&self) -> u64 {
        self.0.connections.load(Ordering::Relaxed)
    }

    /// What the newest connection is sent in.
    pub(crate) fn format(&self) -> OutputFormat {
        self.0.format()
    }

    /// Whether the newest connection took over from another one that ended where it began,
    /// so that the renderer is still playing the end of the first.
    pub(crate) fn continued(&self) -> bool {
        self.0.continued.load(Ordering::Relaxed)
    }

    /// Whether a renderer holds a connection now.
    pub(crate) fn is_connected(&self) -> bool {
        self.0.open.load(Ordering::Relaxed) > 0
    }
}

/// The server. Dropping it closes every connection.
pub(crate) struct PcmRelay {
    url: String,
    shared: Arc<Shared>,
    task: JoinHandle<()>,
}

async fn local_address_towards(renderer: IpAddr) -> Result<IpAddr, StreamError> {
    let io = |e: std::io::Error| StreamError::Io(e.kind().to_string());
    let bind = if renderer.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let socket = UdpSocket::bind(bind).await.map_err(io)?;
    socket.connect((renderer, 9)).await.map_err(io)?;
    Ok(socket.local_addr().map_err(io)?.ip())
}

impl PcmRelay {
    /// Starts serving at an address of this computer that `renderer` can reach, with `live` as
    /// the first source.
    pub(crate) async fn start(
        renderer: IpAddr,
        live: Arc<Live>,
        options: RelayOptions,
    ) -> Result<PcmRelay, StreamError> {
        let address = local_address_towards(renderer).await?;
        Self::start_on(address, live, options).await
    }

    /// Like [`start`](Self::start), on a given address of this computer.
    pub(crate) async fn start_on(
        address: IpAddr,
        live: Arc<Live>,
        options: RelayOptions,
    ) -> Result<PcmRelay, StreamError> {
        let io = |e: std::io::Error| StreamError::Io(e.kind().to_string());
        let listener = match TcpListener::bind(SocketAddr::new(address, options.port)).await {
            Ok(listener) => listener,
            Err(error) => {
                tracing::debug!(%error, port = options.port, "relay: the port is taken, using another");
                TcpListener::bind(SocketAddr::new(address, 0))
                    .await
                    .map_err(io)?
            }
        };
        let port = listener.local_addr().map_err(io)?.port();
        let format = live.format().unwrap_or(OutputFormat::HI_RES);
        let shared = Arc::new(Shared {
            format: Mutex::new(format),
            options,
            slot: Mutex::new(Slot {
                live,
                generation: 0,
            }),
            generation: AtomicU64::new(0),
            switched: AtomicU64::new(0),
            started: AtomicU64::new(u64::MAX),
            switched_notify: Notify::new(),
            sent_frames: AtomicU64::new(0),
            splice_frames: AtomicU64::new(0),
            handoff_frames: AtomicU64::new(0),
            connections: AtomicU64::new(0),
            open: AtomicU64::new(0),
            tracks: Mutex::new(Vec::new()),
            silent: AtomicU64::new(0),
            handoff: Mutex::new(None),
            handoff_counter: AtomicU64::new(0),
            handoffs_done: AtomicU64::new(0),
            handoff_notify: Notify::new(),
            timeline_nanos: AtomicU64::new(0),
            continued: AtomicBool::new(false),
            successor_of: Mutex::new(None),
            handoffs_dropped: AtomicU64::new(0),
        });
        let url = match address {
            IpAddr::V4(a) => format!("http://{a}:{port}{STREAM_PATH}"),
            IpAddr::V6(a) => format!("http://[{a}]:{port}{STREAM_PATH}"),
        };
        let task = tokio::spawn(accept(listener, Arc::clone(&shared)));
        tracing::debug!(%url, "relay: serving");
        Ok(PcmRelay { url, shared, task })
    }

    /// The address the renderer is given. It does not change while this relay lives.
    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    /// An address of the stream that is new to the renderer, so that it fetches it again
    /// instead of taking a stale copy.
    pub(crate) fn fresh_url(&self) -> String {
        let n = self.shared.connections.load(Ordering::Relaxed);
        format!("{}?start={}", self.url, n + 1)
    }

    /// Announces a hand-off: the renderer is about to be told the address this returns as its
    /// next stream. The connection that plays ends at `cut`, and the request for the next
    /// stream, which is the first one that comes while this is pending, is held back until it
    /// has. Only one hand-off is pending: a newer one replaces it.
    ///
    /// The address is the one of the stream itself, not a new one: one kind of renderer works out the
    /// format of a stream it starts, and keeps it for a next stream only when that has the very
    /// same address (a query makes it another stream, whose format it does not look at).
    pub(crate) fn prepare_handoff(&self, cut: Cut) -> String {
        let number = self.shared.handoff_counter.fetch_add(1, Ordering::SeqCst) + 1;
        *lock(&self.shared.handoff) = Some(Handoff { number, cut });
        self.shared.handoff_notify.notify_waiters();
        self.url.clone()
    }

    /// How many announced hand-offs were dropped because the renderer asked for the stream
    /// again on its own. Whoever announced them may have to announce again.
    pub(crate) fn handoffs_dropped(&self) -> u64 {
        self.shared.handoffs_dropped.load(Ordering::SeqCst)
    }

    /// Gives a hand-off up, because the renderer would not take its address.
    pub(crate) fn cancel_handoff(&self) {
        *lock(&self.shared.handoff) = None;
        self.shared.handoff_notify.notify_waiters();
    }

    /// Whether a hand-off is announced and has not happened yet.
    pub(crate) fn handoff_pending(&self) -> bool {
        lock(&self.shared.handoff).is_some()
    }

    /// Whether the audio sent last was already of this song: the point where it begins has
    /// gone by, and a hand-off at it is no longer possible.
    pub(crate) fn has_sent_track(&self, track: &TrackInfo) -> bool {
        lock(&self.shared.tracks)
            .iter()
            .rev()
            .find_map(|(_, t)| t.as_ref())
            == Some(track)
    }

    /// How much audio the stream has carried, over the connections that take over from each
    /// other: the clock that songs are placed on.
    pub(crate) fn timeline(&self) -> Duration {
        Duration::from_nanos(self.shared.timeline_nanos.load(Ordering::Relaxed))
    }

    /// What the newest connection is sent in.
    pub(crate) fn format(&self) -> OutputFormat {
        self.shared.format()
    }

    /// The source that is sent now.
    pub(crate) fn current(&self) -> Arc<Live> {
        self.shared.snapshot().0
    }

    /// How the buffer of the source that is sent now is doing.
    pub(crate) fn status(&self) -> LiveStatus {
        self.current().status()
    }

    /// A view of what has been sent.
    pub(crate) fn meter(&self) -> Meter {
        Meter(Arc::clone(&self.shared))
    }

    /// How many times a renderer has connected.
    pub(crate) fn connections(&self) -> u64 {
        self.meter().connections()
    }

    /// Whether a renderer holds a connection now.
    pub(crate) fn is_connected(&self) -> bool {
        self.meter().is_connected()
    }

    /// How much audio has been sent on the newest connection, silence included.
    pub(crate) fn sent(&self) -> Duration {
        self.meter().sent()
    }

    /// How much silence was sent because the station gave nothing.
    #[cfg(test)]
    pub(crate) fn silence_sent(&self) -> Duration {
        let frames = self.shared.silent.load(Ordering::Relaxed);
        Duration::from_secs_f64(frames as f64 / f64::from(self.shared.format().rate))
    }

    /// The song of the audio that was sent last.
    #[cfg(test)]
    pub(crate) fn track(&self) -> Option<TrackInfo> {
        lock(&self.shared.tracks)
            .last()
            .and_then(|(_, t)| t.clone())
    }

    /// The song of the audio at this point of the stream (how much was sent before it), which
    /// is what the renderer plays when it lags behind what was sent. A station that names no
    /// song gives `None`, whatever came before it.
    pub(crate) fn track_at(&self, sent: Duration) -> Option<TrackInfo> {
        let nanos = u64::try_from(sent.as_nanos()).unwrap_or(u64::MAX);
        let tracks = lock(&self.shared.tracks);
        tracks
            .iter()
            .rev()
            .find(|(at, _)| *at <= nanos)
            .and_then(|(_, track)| track.clone())
    }

    /// Makes `live` the source from the next block on, on every connection, and waits until a
    /// connection has gone over to it (at most `limit`; at once when nothing is connected).
    /// What the old source still had waiting is dropped.
    pub(crate) async fn splice(&self, live: Arc<Live>, limit: Duration) -> Spliced {
        let generation = {
            let mut slot = lock(&self.shared.slot);
            slot.generation += 1;
            slot.live = live;
            self.shared
                .generation
                .store(slot.generation, Ordering::SeqCst);
            slot.generation
        };
        // a hand-off that was announced makes the connection end instead of going over
        let handoff = lock(&self.shared.handoff).as_ref().map(|h| h.number);
        let reached = async {
            loop {
                let notified = self.shared.switched_notify.notified();
                if self.shared.switched.load(Ordering::SeqCst) >= generation
                    || !self.is_connected()
                    || handoff
                        .is_some_and(|n| self.shared.handoffs_done.load(Ordering::SeqCst) >= n)
                {
                    return;
                }
                notified.await;
            }
        };
        let _ = tokio::time::timeout(limit, reached).await;
        // the connection that went over, or ended at the cut, noted how much it had sent
        let frames = if handoff.is_some() {
            self.shared.handoff_frames.load(Ordering::SeqCst)
        } else {
            self.shared.splice_frames.load(Ordering::SeqCst)
        };
        Spliced {
            sent: Duration::from_secs_f64(frames as f64 / f64::from(self.shared.format().rate)),
            at: Instant::now(),
        }
    }
}

impl Drop for PcmRelay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn accept(listener: TcpListener, shared: Arc<Shared>) {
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

struct OpenGuard<'a>(&'a Shared);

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

async fn read_request(socket: &mut TcpStream) -> Result<String, StreamError> {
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

async fn serve(mut socket: TcpStream, shared: &Shared) -> Result<(), StreamError> {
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
fn announced_next(shared: &Shared) -> Option<u64> {
    if shared.open.load(Ordering::SeqCst) == 0 {
        return None;
    }
    lock(&shared.handoff).as_ref().map(|h| h.number)
}

/// Gives up an announced hand-off that a renderer made moot by asking for the stream again on
/// its own. Says whether there was one.
fn drop_moot_handoff(shared: &Shared) -> bool {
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
const SUCCESSOR_WITHIN: Duration = Duration::from_secs(10);

/// Whether this request is the successor of a connection that ended where a hand-off said.
/// Only the first request after it is.
fn take_successor(shared: &Shared) -> bool {
    lock(&shared.successor_of)
        .take()
        .is_some_and(|ended| ended.elapsed() < SUCCESSOR_WITHIN)
}

fn query_number(target: &str, name: &str) -> Option<u64> {
    let query = target.split_once('?')?.1;
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
        .and_then(|value| value.parse().ok())
}

/// Waits until the hand-off `number` has happened. `false` when it was replaced or given up, or
/// the wait is too long.
async fn wait_for_turn(shared: &Shared, number: u64) -> bool {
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
async fn end_for_handoff(socket: &mut TcpStream, shared: &Shared, number: u64) {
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
async fn peer_closed(socket: &TcpStream) {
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

/// Notes that a song (or the lack of one) begins at this point of the stream.
fn record_track(shared: &Shared, track: Option<TrackInfo>) {
    /// The songs that are kept: far more than the renderer's lag can reach back over.
    const KEPT: usize = 64;
    let at = shared.timeline_nanos.load(Ordering::SeqCst);
    let mut tracks = lock(&shared.tracks);
    tracks.push((at, track));
    if tracks.len() > KEPT {
        tracks.remove(0);
    }
}

/// Sends the header and then audio until the renderer goes away.
async fn stream(
    socket: &mut TcpStream,
    shared: &Shared,
    continuing: bool,
) -> Result<(), StreamError> {
    let io = |e: std::io::Error| StreamError::Io(e.kind().to_string());
    let number = shared.connections.fetch_add(1, Ordering::SeqCst) + 1;
    shared.sent_frames.store(0, Ordering::SeqCst);
    shared.splice_frames.store(0, Ordering::SeqCst);
    shared.continued.store(continuing, Ordering::SeqCst);
    let (mut live, mut generation) = shared.snapshot();
    if continuing {
        // The stream goes on where the last connection ended: the same audio, the same clock.
        shared.started.store(generation, Ordering::SeqCst);
    } else {
        shared.timeline_nanos.store(0, Ordering::SeqCst);
        *lock(&shared.tracks) = vec![(0, None)];
        // What a renderer is given is what is playing now. A buffer that a connection has read
        // from before and that waited since is old, and is dropped; a buffer nobody has read
        // from is fresh, and is sent as it is. Either way it is full enough before anything is
        // sent.
        if shared.started.swap(generation, Ordering::SeqCst) == generation {
            live.fifo().clear();
        }
        live.wait_until_ready(shared.options.ready_limit).await;
    }
    // The stream is in the format of the station it carries: each connection has its own header.
    let format = live.format().unwrap_or_else(|| shared.format());
    *lock(&shared.format) = format;
    let frame = format.frame_bytes() as u64;
    let nanos_of = |frames: u64| frames.saturating_mul(1_000_000_000) / u64::from(format.rate);
    tracing::debug!(number, continuing, format = %format.label(), "relay: a connection starts");
    socket.write_all(&format.wav_header()).await.map_err(io)?;
    let mut starved = Duration::ZERO;
    loop {
        if shared.generation.load(Ordering::SeqCst) != generation {
            // a hand-off to another station: the renderer is going over to its next address
            let pending = lock(&shared.handoff).clone();
            if let Some(Handoff {
                number,
                cut: Cut::Now,
            }) = pending
            {
                // the station that comes has said nothing yet: the song of this one is not its
                // song
                record_track(shared, None);
                end_for_handoff(socket, shared, number).await;
                return Ok(());
            }
            (live, generation) = shared.snapshot();
            if live.format().is_some_and(|f| f != format) {
                // this connection has a header that says another format: it cannot carry the
                // station that comes
                tracing::debug!(
                    "relay: the new station is in another format: this connection ends"
                );
                return Ok(());
            }
            shared
                .splice_frames
                .store(shared.sent_frames.load(Ordering::SeqCst), Ordering::SeqCst);
            // the new station has said nothing yet: the song of the old one is not its song
            record_track(shared, None);
            shared.started.store(generation, Ordering::SeqCst);
            shared.switched.store(generation, Ordering::SeqCst);
            shared.switched_notify.notify_waiters();
            starved = Duration::ZERO;
            tracing::debug!(
                generation,
                "relay: this connection goes over to a new station"
            );
            continue;
        }
        let popped = tokio::select! {
            popped = tokio::time::timeout(POLL, live.fifo().pop()) => popped,
            // a renderer that closes its connection is noticed at once, not at the next write:
            // it may be back with a new request before that
            () = peer_closed(socket) => return Ok(()),
        };
        match popped {
            Ok(Some(chunk)) => {
                // a splice that came while waiting: this block belongs to the old station
                if shared.generation.load(Ordering::SeqCst) != generation {
                    continue;
                }
                starved = Duration::ZERO;
                // the song the renderer was told about begins here: this connection ends, and
                // the next one starts with this block
                let pending = lock(&shared.handoff).clone();
                if let Some(Handoff {
                    number,
                    cut: Cut::Track(song),
                }) = pending
                    && chunk.track.as_deref() == Some(&song)
                {
                    live.fifo().push_front(chunk);
                    end_for_handoff(socket, shared, number).await;
                    return Ok(());
                }
                // a song begins where its first block begins
                if let Some(track) = &chunk.track {
                    record_track(shared, Some((**track).clone()));
                }
                socket.write_all(&chunk.bytes).await.map_err(io)?;
                let frames = chunk.bytes.len() as u64 / frame;
                shared.sent_frames.fetch_add(frames, Ordering::SeqCst);
                shared
                    .timeline_nanos
                    .fetch_add(nanos_of(frames), Ordering::SeqCst);
            }
            Ok(None) => {
                // the buffer was closed: another one may have taken its place
                if shared.generation.load(Ordering::SeqCst) == generation {
                    return Ok(());
                }
            }
            Err(_) => {
                starved += POLL;
                if starved >= shared.options.silence_after {
                    // The renderer's connection is never closed because a station is quiet.
                    let piece = Duration::from_millis(250);
                    let bytes = format.silence(piece);
                    socket.write_all(&bytes).await.map_err(io)?;
                    let frames = bytes.len() as u64 / frame;
                    shared.sent_frames.fetch_add(frames, Ordering::SeqCst);
                    shared
                        .timeline_nanos
                        .fetch_add(nanos_of(frames), Ordering::SeqCst);
                    shared.silent.fetch_add(frames, Ordering::SeqCst);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::fifo::Chunk;
    use crate::stream::live::LiveConfig;

    const FORMAT: OutputFormat = OutputFormat {
        rate: 48_000,
        bits: 16,
    };

    fn live() -> Live {
        let live = Live::detached(LiveConfig::new(FORMAT, Duration::from_millis(100)));
        live.note_audio();
        live
    }

    /// A chunk of 10 ms whose every byte is `tag`.
    fn chunk(tag: u8) -> Chunk {
        Chunk {
            bytes: vec![tag; FORMAT.bytes_for(Duration::from_millis(10))],
            duration: Duration::from_millis(10),
            track: None,
        }
    }

    async fn fill(live: &Live, tag: u8, count: usize) {
        for _ in 0..count {
            live.fifo().push(chunk(tag), Duration::from_secs(60)).await;
        }
    }

    async fn relay(first: Live, options: RelayOptions) -> PcmRelay {
        PcmRelay::start_on("127.0.0.1".parse().unwrap(), Arc::new(first), options)
            .await
            .unwrap()
    }

    fn options() -> RelayOptions {
        RelayOptions {
            port: 0,
            silence_after: Duration::from_millis(250),
            ready_limit: Duration::from_secs(3),
            ..RelayOptions::default()
        }
    }

    async fn connect(relay: &PcmRelay) -> TcpStream {
        let address = relay.url().trim_start_matches("http://");
        let address = address.split('/').next().unwrap();
        let mut socket = TcpStream::connect(address).await.unwrap();
        socket
            .write_all(format!("GET {STREAM_PATH} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes())
            .await
            .unwrap();
        socket
    }

    /// Reads the response head and the 44-byte WAV header.
    async fn read_head(socket: &mut TcpStream) -> String {
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            socket.read_exact(&mut byte).await.unwrap();
            head.push(byte[0]);
        }
        let mut wav = [0u8; 44];
        socket.read_exact(&mut wav).await.unwrap();
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[40..44], &u32::MAX.to_le_bytes());
        String::from_utf8(head).unwrap()
    }

    async fn read_bytes(socket: &mut TcpStream, n: usize) -> Vec<u8> {
        let mut data = vec![0; n];
        tokio::time::timeout(Duration::from_secs(5), socket.read_exact(&mut data))
            .await
            .unwrap()
            .unwrap();
        data
    }

    #[tokio::test]
    async fn the_stream_is_served_under_the_type_the_renderer_lists() {
        let first = live();
        fill(&first, 1, 20).await;
        let relay = relay(
            first,
            RelayOptions {
                mime: "audio/x-wav",
                ..options()
            },
        )
        .await;
        let mut socket = connect(&relay).await;
        let head = read_head(&mut socket).await;
        assert!(head.contains("Content-Type: audio/x-wav"), "{head}");
    }

    #[tokio::test]
    async fn a_renderer_gets_a_wav_header_without_a_length_and_then_the_audio() {
        let first = live();
        fill(&first, 1, 20).await;
        let relay = relay(first, options()).await;
        let mut socket = connect(&relay).await;
        let head = read_head(&mut socket).await;
        assert!(head.starts_with("HTTP/1.0 200"), "{head}");
        assert!(head.contains("Content-Type: audio/wav"));
        assert!(!head.to_lowercase().contains("content-length"));
        let audio = read_bytes(&mut socket, 960).await;
        assert!(audio.iter().all(|b| *b == 1));
        assert_eq!(relay.connections(), 1);
    }

    fn tagged(tag: u8, title: &str) -> Chunk {
        Chunk {
            track: Some(Arc::new(TrackInfo {
                title: Some(title.to_string()),
                ..TrackInfo::default()
            })),
            ..chunk(tag)
        }
    }

    #[tokio::test]
    async fn a_station_without_songs_clears_the_song_of_the_one_before_it() {
        let first = live();
        first
            .fifo()
            .push(tagged(1, "Old Song"), Duration::from_secs(60))
            .await;
        fill(&first, 1, 20).await;
        let relay = relay(first, options()).await;
        let mut socket = connect(&relay).await;
        read_head(&mut socket).await;
        read_bytes(&mut socket, 1920 * 3).await;
        assert_eq!(
            relay
                .track_at(Duration::from_millis(5))
                .unwrap()
                .title
                .as_deref(),
            Some("Old Song")
        );
        // a station that names no song takes its place
        let second = live();
        fill(&second, 2, 20).await;
        relay.splice(Arc::new(second), Duration::from_secs(3)).await;
        let mut data = Vec::new();
        while !data.contains(&2) {
            data.extend(read_bytes(&mut socket, 1920).await);
        }
        assert!(
            relay.track().is_none(),
            "the old song is not the new station's"
        );
        let now = relay.sent();
        assert!(relay.track_at(now).is_none());
        // the audio that was sent before the splice still has its song
        assert_eq!(
            relay
                .track_at(Duration::from_millis(5))
                .unwrap()
                .title
                .as_deref(),
            Some("Old Song"),
            "for a renderer that still plays it"
        );
    }

    #[tokio::test]
    async fn a_song_is_the_one_of_the_audio_at_that_point_not_of_what_was_sent_last() {
        let first = live();
        first
            .fifo()
            .push(tagged(1, "One"), Duration::from_secs(60))
            .await;
        fill(&first, 1, 9).await;
        // the second song begins after 100 ms of audio
        first
            .fifo()
            .push(tagged(1, "Two"), Duration::from_secs(60))
            .await;
        fill(&first, 1, 10).await;
        let relay = relay(first, options()).await;
        let mut socket = connect(&relay).await;
        read_head(&mut socket).await;
        read_bytes(&mut socket, 1920 * 20).await;
        let title = |ms| {
            relay
                .track_at(Duration::from_millis(ms))
                .and_then(|t| t.title)
        };
        assert_eq!(title(50).as_deref(), Some("One"));
        assert_eq!(title(100).as_deref(), Some("Two"));
        assert_eq!(relay.track().unwrap().title.as_deref(), Some("Two"));
    }

    /// A connection to this address of the relay (`?next=1` and so on).
    async fn connect_to(relay: &PcmRelay, address: &str) -> TcpStream {
        let host = relay.url().trim_start_matches("http://");
        let host = host.split('/').next().unwrap();
        let mut socket = TcpStream::connect(host).await.unwrap();
        let target = address.trim_start_matches("http://");
        let target = &target[target.find('/').unwrap()..];
        socket
            .write_all(format!("GET {target} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes())
            .await
            .unwrap();
        socket
    }

    #[tokio::test]
    async fn a_hand_off_to_another_station_ends_the_connection_and_the_next_one_goes_on_with_it() {
        let first = live();
        first
            .fifo()
            .push(tagged(1, "Old Song"), Duration::from_secs(60))
            .await;
        fill(&first, 1, 20).await;
        let relay = relay(first, options()).await;
        let mut old = connect(&relay).await;
        read_head(&mut old).await;
        read_bytes(&mut old, 1920).await;
        // the renderer is told the next address, and asks for it at once
        let next = relay.prepare_handoff(Cut::Now);
        assert_eq!(
            next,
            relay.url(),
            "the same address: the format stays known"
        );
        let mut new = connect_to(&relay, &next).await;
        // it is held back: nothing is answered while the old stream plays
        let mut byte = [0u8; 1];
        assert!(
            tokio::time::timeout(Duration::from_millis(300), new.read(&mut byte))
                .await
                .is_err(),
            "the next stream waits for the old one to end"
        );
        let second = live();
        fill(&second, 2, 20).await;
        let spliced = relay.splice(Arc::new(second), Duration::from_secs(3)).await;
        assert!(spliced.sent >= Duration::from_millis(10));
        // the old connection ends (the rest of what it was sent first)
        let mut rest = Vec::new();
        tokio::time::timeout(Duration::from_secs(3), old.read_to_end(&mut rest))
            .await
            .unwrap()
            .unwrap();
        // the old station's audio, and silence once it ran dry: nothing of the new one
        assert!(rest.iter().all(|b| *b <= 1), "only the old station");
        // the next one is let in, with its own header, and plays the new station
        read_head(&mut new).await;
        let audio = read_bytes(&mut new, 1920).await;
        assert!(audio.iter().all(|b| *b == 2), "{audio:?}");
        assert_eq!(relay.connections(), 2);
        assert!(relay.meter().continued());
        assert!(!relay.handoff_pending());
        // the song of the old station does not follow the stream into the new one
        assert!(relay.track().is_none());
        assert_eq!(
            relay
                .track_at(Duration::from_millis(5))
                .unwrap()
                .title
                .as_deref(),
            Some("Old Song"),
            "for the audio that was sent before"
        );
    }

    #[tokio::test]
    async fn a_hand_off_at_a_song_ends_the_connection_where_the_song_begins() {
        let first = live();
        fill(&first, 1, 10).await;
        let relay = relay(first, options()).await;
        let mut old = connect(&relay).await;
        read_head(&mut old).await;
        read_bytes(&mut old, 1920 * 10).await;
        // the next song is announced while the stream plays, and then it arrives
        let song = TrackInfo {
            title: Some("Two".to_string()),
            ..TrackInfo::default()
        };
        let next = relay.prepare_handoff(Cut::Track(song));
        let live = relay.current();
        live.fifo()
            .push(tagged(5, "Two"), Duration::from_secs(60))
            .await;
        fill(&live, 5, 10).await;
        // the old connection ends where the song begins, and sends nothing of it
        let mut rest = Vec::new();
        tokio::time::timeout(Duration::from_secs(3), old.read_to_end(&mut rest))
            .await
            .unwrap()
            .unwrap();
        assert!(rest.iter().all(|b| *b <= 1), "nothing of the second song");
        // the renderer asks for the next stream after the old one has ended: it is still the
        // successor, and starts with the first block of the song
        let mut new = connect_to(&relay, &next).await;
        read_head(&mut new).await;
        let audio = read_bytes(&mut new, 1920).await;
        assert!(audio.iter().all(|b| *b == 5));
        // the song is placed on one clock that goes on over the two connections
        assert_eq!(
            relay
                .track_at(relay.timeline())
                .and_then(|t| t.title)
                .as_deref(),
            Some("Two")
        );
    }

    #[tokio::test]
    async fn a_renderer_that_asks_for_the_stream_again_by_itself_is_not_cut_at_the_song() {
        let first = live();
        fill(&first, 1, 5).await;
        let relay = relay(first, options()).await;
        let mut old = connect(&relay).await;
        read_head(&mut old).await;
        read_bytes(&mut old, 1920 * 5).await;
        // the next song is announced, but the renderer drops its connection and comes back
        relay.prepare_handoff(Cut::Track(TrackInfo {
            title: Some("Two".to_string()),
            ..TrackInfo::default()
        }));
        drop(old);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let mut again = connect(&relay).await;
        read_head(&mut again).await;
        assert!(!relay.handoff_pending(), "it was made moot");
        assert_eq!(relay.handoffs_dropped(), 1);
        // the new connection is not ended where the song begins: it plays through
        let live = relay.current();
        live.fifo()
            .push(tagged(5, "Two"), Duration::from_secs(60))
            .await;
        fill(&live, 5, 10).await;
        let mut data = Vec::new();
        while !data.contains(&5) {
            data.extend(read_bytes(&mut again, 1920).await);
        }
        data.extend(read_bytes(&mut again, 1920 * 3).await);
        assert!(data.iter().filter(|b| **b == 5).count() >= 1920 * 3);
    }

    #[tokio::test]
    async fn a_next_address_that_was_replaced_is_answered_gone() {
        let first = live();
        fill(&first, 1, 20).await;
        let relay = relay(first, options()).await;
        let mut old = connect(&relay).await;
        read_head(&mut old).await;
        let stale = relay.prepare_handoff(Cut::Now);
        let mut waiting = connect_to(&relay, &stale).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        // another hand-off is announced: the first one will not happen
        relay.prepare_handoff(Cut::Now);
        let mut answer = String::new();
        tokio::time::timeout(Duration::from_secs(3), waiting.read_to_string(&mut answer))
            .await
            .unwrap()
            .unwrap();
        assert!(answer.starts_with("HTTP/1.0 410"), "{answer}");
        // and one that was given up is not waited for either
        relay.cancel_handoff();
        assert!(!relay.handoff_pending());
    }

    #[tokio::test]
    async fn the_address_does_not_change_when_the_station_does() {
        let first = live();
        fill(&first, 1, 20).await;
        let relay = relay(first, options()).await;
        let url = relay.url().to_string();
        let mut socket = connect(&relay).await;
        read_head(&mut socket).await;
        let second = live();
        fill(&second, 2, 20).await;
        relay.splice(Arc::new(second), Duration::from_secs(3)).await;
        assert_eq!(relay.url(), url);
    }

    #[tokio::test]
    async fn a_splice_goes_over_to_the_new_station_on_the_same_connection() {
        let first = live();
        fill(&first, 1, 20).await;
        let relay = relay(first, options()).await;
        let mut socket = connect(&relay).await;
        read_head(&mut socket).await;
        // the renderer takes a little, and the relay waits on it
        read_bytes(&mut socket, 960).await;
        let second = live();
        fill(&second, 2, 20).await;
        let spliced = relay.splice(Arc::new(second), Duration::from_secs(3)).await;
        assert!(spliced.sent >= Duration::from_millis(10));
        // from the splice on, only the new station comes, whole blocks of it
        let mut data = Vec::new();
        while !data.contains(&2) {
            data.extend(read_bytes(&mut socket, 960).await);
        }
        let first_new = data.iter().position(|b| *b == 2).unwrap();
        assert_eq!(first_new % 960, 0, "at a block boundary");
        assert!(data[first_new..].iter().all(|b| *b == 2));
        assert_eq!(relay.connections(), 1, "the connection was kept");
    }

    #[tokio::test]
    async fn a_quiet_station_gets_silence_and_the_connection_stays_open() {
        let first = live();
        fill(&first, 1, 10).await;
        let relay = relay(first, options()).await;
        let mut socket = connect(&relay).await;
        read_head(&mut socket).await;
        read_bytes(&mut socket, FORMAT.bytes_for(Duration::from_millis(100))).await;
        // nothing more comes: after a while the renderer is sent silence
        let silence = read_bytes(&mut socket, 960).await;
        assert!(silence.iter().all(|b| *b == 0));
        assert!(relay.silence_sent() > Duration::ZERO);
        assert!(relay.is_connected());
    }

    #[tokio::test]
    async fn a_new_connection_starts_from_what_is_live_not_from_what_waited() {
        let first = live();
        fill(&first, 1, 20).await;
        let relay = relay(first, options()).await;
        let mut old = connect(&relay).await;
        read_head(&mut old).await;
        // the renderer stops reading; old audio piles up for it
        drop(old);
        tokio::time::sleep(Duration::from_millis(200)).await;
        fill(&relay.current(), 7, 50).await;
        let mut socket = connect(&relay).await;
        read_head(&mut socket).await;
        // the waiting audio was dropped when the new connection started; what comes is what
        // arrives after it
        let live = relay.current();
        tokio::spawn(async move {
            loop {
                live.fifo().push(chunk(9), Duration::from_secs(60)).await;
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });
        let audio = read_bytes(&mut socket, 960).await;
        assert!(audio.iter().all(|b| *b == 9), "{audio:?}");
        assert_eq!(relay.connections(), 2);
    }

    #[tokio::test]
    async fn head_answers_with_headers_only_and_another_path_is_not_found() {
        let relay = relay(live(), options()).await;
        let address = relay
            .url()
            .trim_start_matches("http://")
            .split('/')
            .next()
            .unwrap()
            .to_string();
        let mut socket = TcpStream::connect(&address).await.unwrap();
        socket
            .write_all(format!("HEAD {STREAM_PATH} HTTP/1.1\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut answer = String::new();
        socket.read_to_string(&mut answer).await.unwrap();
        assert!(answer.starts_with("HTTP/1.0 200"));
        assert!(answer.ends_with("\r\n\r\n"), "no body");
        let mut socket = TcpStream::connect(&address).await.unwrap();
        socket
            .write_all(b"GET /other HTTP/1.1\r\n\r\n")
            .await
            .unwrap();
        let mut answer = String::new();
        socket.read_to_string(&mut answer).await.unwrap();
        assert!(answer.starts_with("HTTP/1.0 404"));
    }

    #[tokio::test]
    async fn a_range_request_is_answered_as_a_plain_one() {
        let first = live();
        fill(&first, 1, 20).await;
        let relay = relay(first, options()).await;
        let address = relay
            .url()
            .trim_start_matches("http://")
            .split('/')
            .next()
            .unwrap()
            .to_string();
        let mut socket = TcpStream::connect(&address).await.unwrap();
        socket
            .write_all(format!("GET {STREAM_PATH} HTTP/1.1\r\nRange: bytes=0-\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let head = read_head(&mut socket).await;
        assert!(head.starts_with("HTTP/1.0 200"), "{head}");
    }

    #[tokio::test]
    async fn the_port_is_fixed_unless_it_is_taken() {
        let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = taken.local_addr().unwrap().port();
        let relay = relay(live(), RelayOptions { port, ..options() }).await;
        assert!(
            !relay.url().contains(&format!(":{port}/")),
            "{}",
            relay.url()
        );
    }
}
