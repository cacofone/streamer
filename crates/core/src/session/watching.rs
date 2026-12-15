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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::live::{Live, LiveConfig};
    use crate::stream::wavrelay::RelayOptions;
    use crate::upnp::{ControlError, LocalAnswer, LocalControl};
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpStream;

    const FORMAT: OutputFormat = OutputFormat {
        rate: 48_000,
        bits: 24,
    };

    /// A renderer that says it is in this state, and is one more second into the stream at each
    /// reading of its position.
    #[derive(Debug)]
    struct Renderer(&'static str, std::sync::atomic::AtomicU64, bool);

    impl LocalControl for Renderer {
        fn action<'a>(&'a self, name: &'a str, _arguments: &'a str) -> LocalAnswer<'a> {
            Box::pin(async move {
                if self.2 && name == "SetNextAVTransportURI" {
                    return Err(ControlError::Fault {
                        code: 714,
                        description: "no".into(),
                    });
                }
                let inner = match name {
                    "GetTransportInfo" => {
                        format!("<CurrentTransportState>{}</CurrentTransportState>", self.0)
                    }
                    "GetPositionInfo" => {
                        let second = self.1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        format!("<RelTime>0:00:{second:02}</RelTime>")
                    }
                    _ => String::new(),
                };
                Ok::<_, ControlError>(
                    format!(
                        "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><u:R xmlns:u=\"x\">{inner}</u:R></s:Body></s:Envelope>"
                    )
                    .into_bytes(),
                )
            })
        }
    }

    fn transport(state: &'static str) -> AvTransport {
        AvTransport::local(Arc::new(Renderer(state, 1.into(), false)))
    }

    async fn relay() -> Arc<PcmRelay> {
        let live = Live::detached(LiveConfig::new(FORMAT, Duration::from_millis(100)));
        live.note_audio();
        let options = RelayOptions {
            port: 0,
            silence_after: Duration::from_millis(250),
            ready_limit: Duration::from_secs(3),
            ..RelayOptions::default()
        };
        Arc::new(
            PcmRelay::start_on("127.0.0.1".parse().unwrap(), Arc::new(live), options)
                .await
                .unwrap(),
        )
    }

    /// The renderer asks for the stream.
    async fn connect(relay: &PcmRelay) -> TcpStream {
        let address = relay.url().trim_start_matches("http://");
        let address = address.split('/').next().unwrap();
        let mut socket = TcpStream::connect(address).await.unwrap();
        socket
            .write_all(b"GET /stream.wav HTTP/1.1\r\nHost: x\r\n\r\n")
            .await
            .unwrap();
        socket
    }

    async fn until(what: &str, mut ready: impl FnMut() -> bool) {
        for _ in 0..100 {
            if ready() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{what}");
    }

    #[tokio::test]
    async fn a_renderer_that_drops_the_stream_without_playing_it_is_sent_less_from_then_on() {
        let relay = relay().await;
        let caps = FormatCaps::new();
        let cap = Arc::new(Mutex::new(FORMAT));
        let watch = tokio::spawn(watch_format(
            relay.meter(),
            transport("STOPPED"),
            Learning {
                uuid: "u1".to_string(),
                caps: caps.clone(),
            },
            Arc::clone(&cap),
        ));
        let socket = connect(&relay).await;
        until("the renderer is connected", || relay.is_connected()).await;
        // it lets go at once, having shown no sign of playing
        drop(socket);
        until("the cap is lowered", || caps.limit("u1").is_some()).await;
        let lower = below(FORMAT).unwrap();
        assert_eq!(caps.limit("u1"), Some(lower));
        assert_eq!(*lock(&cap), lower);
        watch.abort();
    }

    #[tokio::test]
    async fn a_renderer_that_played_before_it_let_go_is_left_as_it_is() {
        let relay = relay().await;
        let caps = FormatCaps::new();
        let cap = Arc::new(Mutex::new(FORMAT));
        let watch = tokio::spawn(watch_format(
            relay.meter(),
            transport("PLAYING"),
            Learning {
                uuid: "u1".to_string(),
                caps: caps.clone(),
            },
            Arc::clone(&cap),
        ));
        let socket = connect(&relay).await;
        until("the renderer is connected", || relay.is_connected()).await;
        // let the watch see it play
        tokio::time::sleep(Duration::from_millis(600)).await;
        drop(socket);
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert_eq!(caps.limit("u1"), None);
        assert_eq!(*lock(&cap), FORMAT);
        watch.abort();
    }

    #[tokio::test]
    async fn the_lag_is_the_difference_between_what_was_sent_and_where_the_renderer_is() {
        let relay = relay().await;
        let lag = Arc::new(Mutex::new(LagTracker::new()));
        let task = tokio::spawn(poll_lag(
            transport("PLAYING"),
            relay.meter(),
            Arc::clone(&lag),
        ));
        let socket = connect(&relay).await;
        until("the lag was measured", || lock(&lag).lag().is_some()).await;
        task.abort();
        drop(socket);
    }

    fn told() -> Arc<Told> {
        Arc::new(Told {
            named: Mutex::new(Named::generic(FORMAT, "audio/wav")),
            song: Mutex::new(None),
            handoffs: AtomicBool::new(true),
            started_at: Mutex::new(Duration::ZERO),
        })
    }

    fn song() -> crate::stream::TrackInfo {
        crate::stream::TrackInfo {
            artist: Some("Miles".to_string()),
            title: Some("So What".to_string()),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn a_new_song_is_told_to_the_renderer_as_the_next_stream() {
        let relay = relay().await;
        let told = told();
        let task = tokio::spawn(watch_songs(
            Arc::clone(&relay),
            transport("PLAYING"),
            Arc::clone(&told),
        ));
        let socket = connect(&relay).await;
        until("the renderer is connected", || relay.is_connected()).await;
        relay.current().announce_track(song());
        until("the song was told", || lock(&told.song).is_some()).await;
        assert!(relay.handoff_pending());
        assert!(told.handoffs.load(Ordering::SeqCst));
        task.abort();
        drop(socket);
    }

    #[tokio::test]
    async fn a_renderer_that_refuses_the_next_stream_is_not_told_again() {
        let relay = relay().await;
        let told = told();
        let refusing = AvTransport::local(Arc::new(Renderer("PLAYING", 1.into(), true)));
        let task = tokio::spawn(watch_songs(Arc::clone(&relay), refusing, Arc::clone(&told)));
        let socket = connect(&relay).await;
        until("the renderer is connected", || relay.is_connected()).await;
        relay.current().announce_track(song());
        until("the renderer was given up on", || {
            !told.handoffs.load(Ordering::SeqCst)
        })
        .await;
        assert!(!relay.handoff_pending());
        assert!(lock(&told.song).is_none());
        task.abort();
        drop(socket);
    }
}
