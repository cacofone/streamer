use super::*;

/// The buffer that the station fills: the one that is given, played from where it is, or a new
/// one that is started.
pub(super) fn open_live(
    existing: Option<&Arc<Live>>,
    station: &Station,
    options: &PcmOptions,
    max_format: OutputFormat,
    format: OutputFormat,
) -> Arc<Live> {
    let Some(live) = existing else {
        let format = if options.handoff == HandoffMode::Off {
            max_format
        } else {
            format
        };
        return Arc::new(Live::start(&station.url, options.live_config(format)));
    };
    // whatever it holds is played, and the buffer waits for the first audio if empty
    live.release();
    Arc::clone(live)
}

/// The MIME type to send WAV as to a renderer: `audio/wav`, unless the renderer lists only
/// `audio/x-wav`, which it then does not recognise otherwise (a television never asks for the
/// stream).
pub(super) fn wav_mime(sink: &[String]) -> &'static str {
    let lists = |wanted: &str| sink.iter().any(|m| m == wanted);
    if lists("audio/x-wav") && !lists("audio/wav") && !lists("*") && !lists("audio/*") {
        "audio/x-wav"
    } else {
        "audio/wav"
    }
}

/// Whether a renderer says it plays WAV (or does not say what it plays).
pub(super) fn takes_wav(sink: &[String]) -> bool {
    sink.is_empty()
        || sink.iter().any(|m| {
            matches!(
                m.as_str(),
                "audio/wav" | "audio/x-wav" | "audio/vnd.wave" | "audio/wave" | "*" | "audio/*"
            ) || m.starts_with("audio/l16")
        })
}

impl Renderer {
    /// Gives the renderer the station's own address, with its name and logo, and plays it. The
    /// renderer fetches the stream itself.
    pub async fn play_direct(&self, station: &Station, budget: Budget) -> Result<(), PlayError> {
        let container = Container::from_label(station.container.as_deref().unwrap_or(""));
        let meta = StreamMeta {
            station: &station.name,
            logo: station.logo.as_deref(),
            mime: container.mime_types().first().copied(),
            track: None,
            audio: None,
        };
        self.transport
            .start_stream(&station.url, &meta, None, budget)
            .await?;
        Ok(())
    }

    /// What a session needs of this renderer: the options with the type it is sent, that type,
    /// and its address. Fails when it does not say it plays WAV, which is how everything is sent.
    async fn prepare(
        &self,
        options: &PcmOptions,
    ) -> Result<(PcmOptions, &'static str, IpAddr), PlayError> {
        let sink = self.supported_types().await;
        let mime = wav_mime(&sink);
        let mut options = *options;
        options.relay.mime = mime;
        if self.is_local() {
            // a change of format reopens the device, which is a short gap, as a speaker's fresh start
            options.handoff = HandoffMode::FreshStart;
        }
        if !takes_wav(&sink) {
            return Err(PlayError::Unsupported(
                "this renderer does not say it plays WAV, which is how everything is sent to it"
                    .into(),
            ));
        }
        let address: IpAddr = self
            .address
            .parse()
            .map_err(|_| StreamError::Io("the renderer has no usable address".into()))?;
        Ok((options, mime, address))
    }

    /// Plays `station` on this renderer through a new session. `on_loading` is called with the
    /// station's buffer as soon as it exists, so that the caller can show how it fills.
    ///
    /// The best format the renderer is known to take is tried first. A renderer that takes the
    /// stream and does not play it is given 16-bit/44.1 kHz, once, when there is time left; that
    /// format is remembered only if it plays.
    pub async fn start_pcm(
        &self,
        station: &Station,
        options: &PcmOptions,
        caps: &FormatCaps,
        budget: Budget,
        on_loading: &(dyn Fn(Arc<Live>) + Sync),
        on_lower: &(dyn Fn() + Sync),
    ) -> Result<PcmSession, PlayError> {
        self.start_pcm_inner(None, station, options, caps, budget, on_loading, on_lower)
            .await
    }

    /// Plays `station` on this renderer through a new session, from a buffer that already
    /// exists: the one of the station on the speaker that it is moved from (B4), or that was
    /// kept while nothing was fed. The renderer is sent what the buffer holds, oldest first, in
    /// the format it was decoded to; if the renderer will not take that, it is an error, as the
    /// buffer cannot be decoded again.
    pub async fn start_pcm_from(
        &self,
        live: Arc<Live>,
        station: &Station,
        options: &PcmOptions,
        caps: &FormatCaps,
        budget: Budget,
    ) -> Result<PcmSession, PlayError> {
        self.start_pcm_inner(Some(live), station, options, caps, budget, &|_| {}, &|| {})
            .await
    }

    /// The relay that serves the buffer to the speaker: in memory to a sound card of this
    /// computer, over the network to a speaker.
    async fn start_relay(
        &self,
        live: &Arc<Live>,
        options: RelayOptions,
        address: IpAddr,
    ) -> Result<Arc<PcmRelay>, PlayError> {
        Ok(Arc::new(match &self.local {
            Some(local) => PcmRelay::start_pipe(&local.pipes, Arc::clone(live), options)?,
            None => PcmRelay::start(address, Arc::clone(live), options).await?,
        }))
    }

    #[allow(clippy::too_many_arguments)]
    async fn start_pcm_inner(
        &self,
        existing: Option<Arc<Live>>,
        station: &Station,
        options: &PcmOptions,
        caps: &FormatCaps,
        budget: Budget,
        on_loading: &(dyn Fn(Arc<Live>) + Sync),
        on_lower: &(dyn Fn() + Sync),
    ) -> Result<PcmSession, PlayError> {
        let (options, mime, address) = self.prepare(options).await?;
        let options = &options;
        let modes = self.modes().map_or_else(ModeSet::default, ModeSet::new);
        let quality = caps.settings(&self.uuid).quality;
        // a fixed quality is sent as it is, and never lowered
        let mut max_format = match quality {
            Quality::Fixed(format) => format,
            Quality::Auto => OutputFormat::LADDER[step_for(caps.limit(&self.uuid))],
        };
        let mut lowered = false;
        loop {
            // The relay serves the stream at once, and the station fills behind it: the renderer
            // gets silence until the buffer holds the prefill. The header has to name a format
            // before the station is decoded, so it is the one the playlist recorded for the
            // station, up to what the renderer takes; the station is converted to it.
            let format = first_format(station, max_format, modes);
            let live = open_live(existing.as_ref(), station, options, max_format, format);
            on_loading(Arc::clone(&live));
            let format = live.format().unwrap_or(format);
            tracing::info!(speaker = %self.name, station = %station.name, format = %format.label(), "starting the stream");
            // the song is not known yet: the renderer is told it at the next song
            let named = Named::of(station, options.handoff, format, mime);
            let relay_options = RelayOptions {
                silence_first: true,
                ..options.relay
            };
            let relay = self.start_relay(&live, relay_options, address).await?;
            let meta = named.meta(None);
            let attempt = attempt_with_retry(
                &self.transport,
                relay.url(),
                &meta,
                Some(relay.meter()),
                budget,
                2,
            );
            let fill = live.wait_until_ready(budget.cap(options.load_limit));
            let Some(played) = start_while_filling(attempt, fill).await else {
                // the station did not fill in time: it is down
                tracing::debug!(station = %station.name, "player: the buffer of the station did not fill in time");
                self.transport.stop_in_background();
                return Err(StreamError::Timeout.into());
            };
            match self.transport.stop_after(played) {
                Ok(()) => {
                    if lowered {
                        caps.learn_cap(&self.uuid, max_format);
                    }
                    // the speaker sounds: from here the buffer is fed to it, oldest block first
                    live.resume();
                    return Ok(PcmSession::new(
                        relay,
                        self.transport.clone(),
                        *options,
                        named,
                        max_format,
                        modes,
                        // what a device of this computer refuses is never learned as a ceiling
                        (!self.is_local()).then(|| Learning {
                            uuid: self.uuid.clone(),
                            caps: caps.clone(),
                        }),
                    ));
                }
                // a device of this computer is never given a lower ceiling because it refused
                Err(Failure::Refused)
                    if !self.is_local()
                        && existing.is_none()
                        && quality == Quality::Auto
                        && max_format != OutputFormat::SAFE
                        && budget.room_for_an_attempt() =>
                {
                    tracing::debug!(from = %format.label(), "player: the renderer would not play this format: trying 16-bit/44.1 kHz");
                    drop(relay);
                    on_lower();
                    max_format = OutputFormat::SAFE;
                    lowered = true;
                }
                Err(failure) => return Err(ControlError::from(failure).into()),
            }
        }
    }
}

/// The format of a stream's first connection: what the playlist recorded for the station, up to
/// `max`. A station with no recorded quality is taken as CD quality.
pub(super) fn first_format(station: &Station, max: OutputFormat, modes: ModeSet) -> OutputFormat {
    OutputFormat::native_in(
        station.sample_rate().unwrap_or(44_100),
        station.bit_depth(),
        max,
        modes,
    )
}

/// Runs the start on the renderer and the station's fill side by side. The start ends the
/// moment it has played; but the station must have filled as well, and a station that has not
/// when its time is up is down: `None`. A station that fills while the renderer is still
/// starting is waited for no more. A start that failed is given back at once: the relay sends
/// silence first, so the failure of the renderer does not depend on the station, and the
/// station's time running out later must not hide it.
pub(super) async fn start_while_filling<T, E>(
    attempt: impl std::future::Future<Output = Result<T, E>>,
    fill: impl std::future::Future<Output = bool>,
) -> Option<Result<T, E>> {
    tokio::pin!(attempt, fill);
    let mut filled = false;
    let mut played = None;
    loop {
        tokio::select! {
            ok = &mut fill, if !filled => {
                if !ok {
                    return None;
                }
                filled = true;
            }
            result = &mut attempt, if played.is_none() => {
                if result.is_err() {
                    return Some(result);
                }
                played = Some(result);
            }
        }
        if filled && played.is_some() {
            return played;
        }
    }
}
