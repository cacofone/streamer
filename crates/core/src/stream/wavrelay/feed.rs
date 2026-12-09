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

/// Sends the header and then audio until the renderer goes away.
pub(super) async fn stream(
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
