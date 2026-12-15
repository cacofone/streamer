use super::*;

/// The audio between the station and the listener: what waits to be sent, and what the renderer
/// holds (the lag, though never more than was sent on this connection).
pub(super) fn cushion(waiting: Duration, lag: Duration, sent: Duration) -> Duration {
    waiting + lag.min(sent)
}

/// What a session writes down about its renderer as it goes: who it is, and the memory that
/// keeps what is found out.
#[derive(Clone)]
pub(super) struct Learning {
    pub(super) uuid: String,
    pub(super) caps: FormatCaps,
}

/// A renderer that is being played to through one stream. Dropping it ends the stream.
pub struct PcmSession {
    pub(super) relay: Arc<PcmRelay>,
    pub(super) transport: AvTransport,
    pub(super) lag: Arc<Mutex<LagTracker>>,
    pub(super) told: Arc<Told>,
    pub(super) tasks: Vec<JoinHandle<()>>,
    pub(super) options: PcmOptions,
    /// The best format the renderer takes: a station is sent in its own, up to this.
    pub(super) max_format: Arc<Mutex<OutputFormat>>,
    /// The exact modes of a device of this computer; empty for a speaker.
    pub(super) modes: ModeSet,
}

impl PcmSession {
    pub(super) fn new(
        relay: Arc<PcmRelay>,
        transport: AvTransport,
        options: PcmOptions,
        named: Named,
        max_format: OutputFormat,
        modes: ModeSet,
        learning: Option<Learning>,
    ) -> PcmSession {
        let max_format = Arc::new(Mutex::new(max_format));
        let lag = Arc::new(Mutex::new(LagTracker::new()));
        let told = Arc::new(Told {
            named: Mutex::new(named),
            song: Mutex::new(None),
            handoffs: AtomicBool::new(options.handoff == HandoffMode::Gapless),
            started_at: Mutex::new(Duration::ZERO),
        });
        let mut tasks = vec![tokio::spawn(poll_lag(
            transport.clone(),
            relay.meter(),
            Arc::clone(&lag),
        ))];
        if options.handoff == HandoffMode::Gapless {
            tasks.push(tokio::spawn(watch_songs(
                Arc::clone(&relay),
                transport.clone(),
                Arc::clone(&told),
            )));
        }
        // a device of this computer is never sent less because it dropped a stream: it is told
        // exactly what it opens, and a failure is an error, not a lesson
        if let Some(learning) = learning {
            tasks.push(tokio::spawn(watch_format(
                relay.meter(),
                transport.clone(),
                learning,
                Arc::clone(&max_format),
            )));
        }
        PcmSession {
            relay,
            transport,
            lag,
            told,
            tasks,
            options,
            max_format,
            modes,
        }
    }

    /// A session with no renderer behind it, serving `live` on this computer's loopback
    /// address. For the tests of what is built on sessions.
    #[allow(clippy::expect_used)] // for tests only: the addresses are fixed
    pub async fn detached(live: Arc<Live>) -> PcmSession {
        let service = crate::upnp::Service {
            service_type: "urn:schemas-upnp-org:service:AVTransport:1".to_string(),
            kind: crate::upnp::ServiceKind::AVTransport,
            version: 1,
            service_id: String::new(),
            scpd_url: "http://127.0.0.1:1/scpd".to_string(),
            control_url: "http://127.0.0.1:1/ctl".to_string(),
            event_sub_url: None,
        };
        let transport = AvTransport::new(&service, "127.0.0.1").expect("a loopback address");
        let options = PcmOptions {
            relay: RelayOptions {
                port: 0,
                ..RelayOptions::default()
            },
            handoff: HandoffMode::Off,
            ..PcmOptions::default()
        };
        let relay = PcmRelay::start_on(
            "127.0.0.1".parse().expect("an address"),
            live,
            options.relay,
        )
        .await
        .expect("the loopback address can be bound");
        PcmSession::new(
            Arc::new(relay),
            transport,
            options,
            Named::generic(OutputFormat::HI_RES, "audio/wav"),
            OutputFormat::HI_RES,
            ModeSet::default(),
            None,
        )
    }

    /// The address the renderer was given first.
    pub fn url(&self) -> &str {
        self.relay.url()
    }

    /// What is sent to the renderer.
    pub fn format(&self) -> OutputFormat {
        self.relay.format()
    }

    /// How the buffer of the station that is sent now is doing: the audio that waits here to be
    /// sent, and the audio the renderer holds of it that it has not played yet. Both are
    /// cushion against the station stalling, and the renderer takes audio as soon as it comes,
    /// so the second is most of it.
    pub fn status(&self) -> LiveStatus {
        let mut status = self.relay.status();
        let (lag, _) = self.lag();
        status.buffered = cushion(status.buffered, lag, self.relay.sent());
        status
    }

    /// The song that is heard now: the one of the audio the renderer plays, which is what was
    /// sent a lag ago. A station that names no song has none, whatever played before it.
    pub fn track(&self) -> Option<TrackInfo> {
        let (lag, _) = self.lag();
        // A renderer that was started afresh plays from where the stream was then, and has
        // heard none of what came before it, however long the lag was.
        let heard = self
            .relay
            .timeline()
            .saturating_sub(lag)
            .max(*lock(&self.told.started_at));
        self.relay.track_at(heard)
    }

    /// Whether the renderer is told the station and each song as the next stream. It stops
    /// being so when a renderer refuses a next address.
    pub(crate) fn hands_off(&self) -> bool {
        self.told.handoffs.load(Ordering::SeqCst)
    }

    /// How long the renderer plays behind what is sent: measured, else the last measured on
    /// this renderer, else a guess. Also says how many readings the measurement stands on.
    pub fn lag(&self) -> (Duration, usize) {
        let tracker = lock(&self.lag);
        (tracker.lag_or_default(), tracker.samples())
    }

    /// Pauses: the speaker is sent silence on the connection it has, and the station goes on
    /// filling the buffer, which drops its oldest block when it is full. Nothing is sent to the
    /// speaker's transport.
    pub fn pause_feed(&self) {
        self.relay.current().pause();
    }

    /// The buffer that is fed to the speaker, for keeping it when the speaker changes.
    pub fn buffer(&self) -> Arc<Live> {
        self.relay.current()
    }

    /// Whether the speaker holds the connection of the stream.
    pub fn is_connected(&self) -> bool {
        self.relay.is_connected()
    }

    /// Feeds the speaker from the oldest block that is left, on the connection it has.
    pub fn resume_feed(&self) {
        self.relay.current().resume();
    }

    /// Resumes on a speaker that has no connection any more (it was stopped, or something else
    /// played): it is given the stream again, and the buffer is not dropped.
    pub async fn resume_buffered(&self) -> Result<(), ControlError> {
        let live = self.relay.current();
        live.release();
        self.relay.keep_buffer_for_next_connection();
        let _ = self.transport.stop().await;
        self.relay.cancel_handoff();
        let started = self.start_again().await;
        if started.is_ok() {
            live.resume();
        }
        started
    }

    /// Plays on from the live point after a pause: the renderer is stopped and given a fresh
    /// address of the same stream, so that what waited in the buffers is not played.
    pub async fn restart(&self) -> Result<(), ControlError> {
        // the renderer may already be stopped
        let _ = self.transport.stop().await;
        self.relay.cancel_handoff();
        self.start_again().await
    }

    /// Gives the renderer the stream again under a fresh address, with what it was told last.
    async fn start_again(&self) -> Result<(), ControlError> {
        let named = lock(&self.told.named).clone();
        let song = lock(&self.told.song).clone();
        let meta = named.meta(song.as_ref());
        let meter = Some(self.relay.meter());
        let url = self.relay.fresh_url();
        self.transport
            .start_stream(&url, &meta, meter, Budget::start())
            .await
    }
}

impl std::fmt::Debug for PcmSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PcmSession")
            .field("url", &self.relay.url())
            .finish_non_exhaustive()
    }
}

impl Drop for PcmSession {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}
