use super::*;

/// How long a station may take to say what its first song is, before the renderer is told
/// about the station without one.
pub(super) const FIRST_SONG_WAIT: Duration = Duration::from_millis(1500);

/// The result of a switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Switched {
    /// When the stream went over to the new station.
    pub spliced: Spliced,
    /// How long the renderer still plays the old station: the measured lag.
    pub lag: Duration,
    /// How many readings the lag stands on; none means it is a guess.
    pub lag_samples: usize,
    /// When the new station is heard.
    pub heard_at: Instant,
}

impl PcmSession {
    /// Fetches `station` behind the one that plays, and when it is ready goes over to it. The
    /// renderer is told the station and its logo as the next stream, when it takes that; else
    /// the stream goes over inside the connection. `on_loading` is called with the new
    /// station's buffer at once. Dropping this future gives the new station up, and the old
    /// one plays on.
    pub async fn switch(
        &self,
        station: &Station,
        on_loading: &(dyn Fn(Arc<Live>) + Sync),
    ) -> Result<Switched, PlayError> {
        let live = Arc::new(Live::start(&station.url, self.live_config()));
        on_loading(Arc::clone(&live));
        if !live.wait_until_ready(self.options.load_limit).await {
            return Err(StreamError::Timeout.into());
        }
        tracing::debug!(
            fill = live.status().percent(),
            buffered = ?live.status().buffered,
            "session: the new station is ready: the stream goes over to it"
        );
        match self.options.handoff {
            HandoffMode::FreshStart => return self.start_afresh(station, live).await,
            HandoffMode::Gapless if self.hands_off() => self.announce(station, &live).await,
            _ => {}
        }
        Ok(self.splice_now(live).await)
    }

    /// Starts the new station on the renderer as a stream of its own, which is what makes a
    /// renderer show its format. The connection that plays ends where the new station begins,
    /// and the renderer is given the next address of the stream as a new start: what it still
    /// held of the old station is dropped, so there is a short silence.
    async fn start_afresh(
        &self,
        station: &Station,
        live: Arc<Live>,
    ) -> Result<Switched, PlayError> {
        let named = self.named(station, &live);
        // the connection that plays ends at the cut; the renderer is then given the stream under
        // an address it has not loaded before, so that it starts it and looks at it afresh
        self.relay.prepare_handoff(Cut::Now);
        let url = self.relay.fresh_url();
        let spliced = self.relay.splice(live, Duration::from_secs(5)).await;
        // the renderer plays nothing of what came before this point, whatever lag it had
        *lock(&self.told.started_at) = self.relay.timeline();
        let started = self
            .transport
            .start_stream(
                &url,
                &named.meta(None),
                Some(self.relay.meter()),
                Budget::start(),
            )
            .await;
        if let Err(error) = started {
            self.relay.cancel_handoff();
            return Err(error.into());
        }
        *lock(&self.told.named) = named;
        *lock(&self.told.song) = None;
        let (lag, lag_samples) = self.lag();
        tracing::debug!(sent = ?spliced.sent, "session: the new station was started afresh");
        Ok(Switched {
            spliced,
            lag,
            lag_samples,
            // it plays as the renderer reports that it does
            heard_at: Instant::now(),
        })
    }

    /// How the next station is decoded: in its own format when it can be given a connection of
    /// its own, else in the format of the connection that plays.
    fn live_config(&self) -> LiveConfig {
        let own = match self.options.handoff {
            HandoffMode::Off => false,
            HandoffMode::FreshStart => true,
            HandoffMode::Gapless => self.hands_off(),
        };
        self.options.sized(if own {
            LiveConfig::native(*lock(&self.max_format), self.modes, self.options.prefill)
        } else {
            LiveConfig::new(self.format(), self.options.prefill)
        })
    }

    /// What the renderer is told about the station, in the format its buffer was decoded to.
    fn named(&self, station: &Station, live: &Live) -> Named {
        let format = live.format().unwrap_or(self.format());
        Named::of(
            station,
            self.options.handoff,
            format,
            self.options.relay.mime,
        )
    }

    /// Tells the renderer the next address, with the details of the station that is to play.
    /// When the renderer refuses, hand-offs are given up and the stream goes over by itself.
    async fn announce(&self, station: &Station, live: &Live) {
        let named = self.named(station, live);
        let song = live.wait_for_track(FIRST_SONG_WAIT).await;
        let url = self.relay.prepare_handoff(Cut::Now);
        match self
            .transport
            .set_next_stream_meta(&url, &named.meta(song.as_ref()))
            .await
        {
            Ok(()) => {
                *lock(&self.told.named) = named;
                *lock(&self.told.song) = song;
            }
            Err(error) => {
                tracing::debug!(%error, "session: the renderer would not take the next stream");
                self.relay.cancel_handoff();
                self.told.handoffs.store(false, Ordering::SeqCst);
            }
        }
    }

    /// Goes over to a station whose buffer is already ready; also when it is not full.
    pub(crate) async fn splice_now(&self, live: Arc<Live>) -> Switched {
        let spliced = self.relay.splice(live, Duration::from_secs(5)).await;
        let (lag, lag_samples) = self.lag();
        tracing::debug!(
            sent = ?spliced.sent,
            ?lag,
            lag_samples,
            handed_off = self.relay.meter().continued(),
            "session: the stream went over to the new station"
        );
        Switched {
            spliced,
            lag,
            lag_samples,
            heard_at: spliced.at + lag,
        }
    }
}
