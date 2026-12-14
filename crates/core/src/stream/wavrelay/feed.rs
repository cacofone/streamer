//! What one response is made of: the audio of the endless stream, written to the renderer.

use super::*;

/// Notes that a song (or the lack of one) begins at this point of the stream.
pub(super) fn record_track(shared: &Shared, track: Option<TrackInfo>) {
    /// The songs that are kept: far more than the renderer's lag can reach back over.
    const KEPT: usize = 64;
    let at = shared.timeline_nanos.load(Ordering::SeqCst);
    let mut tracks = lock(&shared.tracks);
    tracks.push((at, track));
    if tracks.len() > KEPT {
        tracks.remove(0);
    }
}

/// How the audio of one connection is counted: its format, and what has gone out so far.
struct Out<'a> {
    shared: &'a Shared,
    format: OutputFormat,
    frame: u64,
}

impl Out<'_> {
    /// Writes audio to the renderer and counts it, on the clock of the stream.
    async fn write(&self, socket: &mut dyn Io, bytes: &[u8]) -> Result<u64, StreamError> {
        socket
            .write_all(bytes)
            .await
            .map_err(|e| StreamError::Io(e.kind().to_string()))?;
        let frames = bytes.len() as u64 / self.frame;
        let nanos = frames.saturating_mul(1_000_000_000) / u64::from(self.format.rate);
        self.shared.sent_frames.fetch_add(frames, Ordering::SeqCst);
        self.shared
            .timeline_nanos
            .fetch_add(nanos, Ordering::SeqCst);
        Ok(frames)
    }
}

/// Starts a connection: what it carries, from where on, and in what format. A connection that
/// continues the last one goes on where that ended; a new one starts with a full buffer.
async fn begin(shared: &Shared, continuing: bool) -> (Arc<Live>, u64) {
    shared.connections.fetch_add(1, Ordering::SeqCst);
    shared.sent_frames.store(0, Ordering::SeqCst);
    shared.splice_frames.store(0, Ordering::SeqCst);
    shared.continued.store(continuing, Ordering::SeqCst);
    let (live, generation) = shared.snapshot();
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
        let keep = shared.keep.swap(false, Ordering::SeqCst);
        if shared.started.swap(generation, Ordering::SeqCst) == generation && !keep {
            live.fifo().clear();
        }
        if !shared.options.silence_first {
            live.wait_until_ready(shared.options.ready_limit).await;
        }
    }
    (live, generation)
}

/// What a connection does when the station behind it has changed.
enum Switched {
    /// The renderer is sent on to its next address: this connection is over.
    End,
    /// The audio goes on over this connection, from this buffer.
    Go(Arc<Live>, u64),
}

/// A hand-off to another station: the renderer is going over to its next address, or this
/// connection carries the new station on.
async fn switch(socket: &mut dyn Io, shared: &Shared, format: OutputFormat) -> Switched {
    let pending = lock(&shared.handoff).clone();
    if let Some(Handoff {
        number,
        cut: Cut::Now,
    }) = pending
    {
        // the station that comes has said nothing yet: the song of this one is not its song
        record_track(shared, None);
        end_for_handoff(socket, shared, number).await;
        return Switched::End;
    }
    let (live, generation) = shared.snapshot();
    if live.format().is_some_and(|f| f != format) {
        // this connection has a header that says another format: it cannot carry the station
        // that comes
        tracing::debug!("relay: the new station is in another format: this connection ends");
        return Switched::End;
    }
    shared
        .splice_frames
        .store(shared.sent_frames.load(Ordering::SeqCst), Ordering::SeqCst);
    // the new station has said nothing yet: the song of the old one is not its song
    record_track(shared, None);
    shared.started.store(generation, Ordering::SeqCst);
    shared.switched.store(generation, Ordering::SeqCst);
    shared.switched_notify.notify_waiters();
    tracing::debug!(
        generation,
        "relay: this connection goes over to a new station"
    );
    Switched::Go(live, generation)
}

/// Sends the header and then audio until the renderer goes away.
pub(super) async fn stream(
    socket: &mut dyn Io,
    shared: &Shared,
    continuing: bool,
) -> Result<(), StreamError> {
    let (mut live, mut generation) = begin(shared, continuing).await;
    // The stream is in the format of the station it carries: each connection has its own header.
    let format = live.format().unwrap_or_else(|| shared.format());
    *lock(&shared.format) = format;
    let out = Out {
        shared,
        format,
        frame: format.frame_bytes() as u64,
    };
    tracing::debug!(continuing, format = %format.label(), "relay: a connection starts");
    socket
        .write_all(&format.wav_header())
        .await
        .map_err(|e| StreamError::Io(e.kind().to_string()))?;
    let mut starved = Duration::ZERO;
    // A connection that was served at once is sent silence until the station has filled the
    // buffer: first a good lead, so that the renderer can start, then in real time.
    let mut filling = shared.options.silence_first && !continuing;
    let mut lead = Duration::from_secs(2);
    loop {
        if filling && live.is_ready() {
            filling = false;
        }
        if filling && shared.generation.load(Ordering::SeqCst) == generation {
            let bytes = format.silence(lead);
            lead = Duration::from_millis(250);
            let frames = out.write(socket, &bytes).await?;
            shared.silent.fetch_add(frames, Ordering::SeqCst);
            tokio::select! {
                () = tokio::time::sleep(POLL) => {}
                () = peer_closed(socket) => return Ok(()),
            }
            continue;
        }
        if shared.generation.load(Ordering::SeqCst) != generation {
            match switch(socket, shared, format).await {
                Switched::End => return Ok(()),
                Switched::Go(next, number) => (live, generation) = (next, number),
            }
            starved = Duration::ZERO;
            continue;
        }
        if live.is_paused() {
            // paused: the connection is kept and fed silence in real time, and the station goes
            // on filling the buffer
            let bytes = format.silence(POLL);
            let frames = out.write(socket, &bytes).await?;
            shared.silent.fetch_add(frames, Ordering::SeqCst);
            tokio::select! {
                () = tokio::time::sleep(POLL) => {}
                () = peer_closed(socket) => return Ok(()),
            }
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
                out.write(socket, &chunk.bytes).await?;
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
                    let bytes = format.silence(Duration::from_millis(250));
                    let frames = out.write(socket, &bytes).await?;
                    shared.silent.fetch_add(frames, Ordering::SeqCst);
                }
            }
        }
    }
}
