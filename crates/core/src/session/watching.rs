use super::*;

/// How often the songs of the station are looked at and the renderer's position is read.
const POLL: Duration = Duration::from_millis(250);

/// A renderer that closes its connection within seconds of getting it, without ever having
/// played, does not take the format that it was sent: from then on it is sent less. The cap is
/// kept for the next start (see [`FormatCaps::take_changed`]).
pub(super) async fn watch_format(
    meter: Meter,
    transport: AvTransport,
    learning: Learning,
    cap: Arc<Mutex<OutputFormat>>,
) {
    const SETTLED: Duration = Duration::from_secs(8);
    let mut seen = meter.connections();
    let mut started: Option<Instant> = None;
    let mut played = false;
    let mut format = meter.format();
    loop {
        tokio::time::sleep(POLL).await;
        if meter.connections() != seen {
            seen = meter.connections();
            started = Some(Instant::now());
            played = false;
            format = meter.format();
        }
        let Some(since) = started else { continue };
        let state = transport.state().await.unwrap_or_default();
        if state == TransportState::Playing {
            played = true;
        }
        if meter.is_connected() {
            if since.elapsed() > SETTLED {
                started = None;
            }
            continue;
        }
        started = None;
        if played || since.elapsed() > SETTLED {
            continue;
        }
        let Some(lower) = below(format) else { continue };
        let merged = learning.caps.learn_cap(&learning.uuid, lower);
        *lock(&cap) = merged;
        tracing::debug!(format = %format.label(), cap = %merged.label(), "session: the renderer dropped the stream without playing it: it is sent less from now on");
    }
}

/// Reads the position of the renderer and sets it against what the relay has sent.
pub(super) async fn poll_lag(transport: AvTransport, meter: Meter, lag: Arc<Mutex<LagTracker>>) {
    let mut connection = meter.connections();
    loop {
        tokio::time::sleep(POLL).await;
        if !meter.is_connected() {
            continue;
        }
        let before = meter.sent();
        let Ok(position) = transport.position().await else {
            continue;
        };
        let after = meter.sent();
        // the answer was made somewhere between the two readings
        let sent = before + after.saturating_sub(before) / 2;
        let mut tracker = lock(&lag);
        if meter.connections() != connection {
            connection = meter.connections();
            if meter.continued() {
                // the renderer is still playing the end of the stream that was handed over
                tracker.continue_after_handoff();
            } else {
                tracker.reset();
            }
        }
        tracker.observe(sent, position.unwrap_or_default());
    }
}

/// Tells the renderer each new song of the station that plays, as the next stream, and has the
/// relay end the connection where the song begins.
pub(super) async fn watch_songs(relay: Arc<PcmRelay>, transport: AvTransport, told: Arc<Told>) {
    let mut dropped = relay.handoffs_dropped();
    loop {
        tokio::time::sleep(POLL).await;
        // A hand-off that the renderer made moot (it asked for the stream again by itself) was
        // not carried out, and its song is not shown on the renderer. It is not announced
        // again: a renderer that does this at every announcement would be kept reconnecting.
        if relay.handoffs_dropped() != dropped {
            dropped = relay.handoffs_dropped();
            tracing::debug!("session: the renderer reconnected on its own at a song announcement");
        }
        if !told.handoffs.load(Ordering::SeqCst) || !relay.is_connected() || relay.handoff_pending()
        {
            continue;
        }
        let Some(song) = relay.current().latest_track() else {
            continue;
        };
        if lock(&told.song).as_ref() == Some(&song) {
            continue;
        }
        // the start of the song has gone by already: there is no place left to end the stream
        if relay.has_sent_track(&song) {
            *lock(&told.song) = Some(song);
            continue;
        }
        let url = relay.prepare_handoff(Cut::Track(song.clone()));
        let named = lock(&told.named).clone();
        match transport
            .set_next_stream_meta(&url, &named.meta(Some(&song)))
            .await
        {
            Ok(()) => {
                tracing::debug!(song = ?song.headline(), %url, "session: the renderer was told the next song");
                *lock(&told.song) = Some(song);
            }
            Err(error) => {
                tracing::debug!(%error, "session: the renderer would not take the next song");
                relay.cancel_handoff();
                told.handoffs.store(false, Ordering::SeqCst);
            }
        }
    }
}
