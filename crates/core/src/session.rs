//! Playing stations on a renderer through one endless stream.
//!
//! A [`PcmSession`] gives a renderer one stream: this computer decodes every station and serves
//! it as WAV (see `PcmRelay`). A new station is fetched and decoded behind the one that plays,
//! and when it is ready the stream goes over to it.
//!
//! A renderer shows what it was told when a stream was given to it: the name, the logo and the
//! song. [`HandoffMode`] says how that is kept right when the station changes:
//!
//! - **Gapless** (the default): the renderer is given the stream again as its next stream, with
//!   the new details, and the relay ends the connection exactly where the new station or song
//!   begins. The renderer asks for it at once and is kept waiting until then, so the audio goes
//!   on from the same buffer. The next address is the very same address: one kind of renderer works out
//!   the format of a stream it starts, and keeps it only for a next stream that has the same
//!   address as the one that plays.
//! - **Fresh start**: the new station is started on the renderer as a stream of its own, with a
//!   normal start, at the price of a short silence at the switch. Songs inside a station are
//!   not told to the renderer.
//! - **Off**: the renderer is told `Cacofone` once and nothing else, and no connection is ever
//!   ended; the stream goes over to the new station inside the connection.
//!
//! What the renderer plays lags behind what the relay sends by the audio it has taken in
//! advance. [`PcmSession::lag`] says how long that is, measured from the position the renderer
//! reports (see [`crate::stream::lag`]), so a front end can change its display at the moment the
//! listener hears the new station.

use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tokio::task::JoinHandle;

use crate::budget::Budget;
use crate::formats::{FormatCaps, Quality, below, step_for};
use crate::playlist::Station;
use crate::renderer::{PlayError, Renderer};
use crate::stream::StreamError;
use crate::stream::lag::LagTracker;
use crate::stream::live::{Live, LiveConfig, LiveStatus};
use crate::stream::pcm::{ModeSet, OutputFormat};
use crate::stream::probe::Container;
use crate::stream::tags::TrackInfo;
use crate::stream::wavrelay::{Cut, Meter, PcmRelay, RelayOptions, Spliced};
use crate::upnp::attempt::{Failure, attempt_with_retry};
use crate::upnp::{AudioInfo, AvTransport, ControlError, StreamMeta, TransportState};

/// The audio between the station and the listener: what waits to be sent, and what the renderer
/// holds (the lag, though never more than was sent on this connection).
fn cushion(waiting: Duration, lag: Duration, sent: Duration) -> Duration {
    waiting + lag.min(sent)
}

fn audio_of(format: OutputFormat) -> AudioInfo {
    AudioInfo {
        sample_rate: format.rate,
        bits: format.bits,
        channels: crate::stream::pcm::CHANNELS,
    }
}

/// What the renderer shows as the title of the stream when it is not told the station.
pub(crate) const STREAM_TITLE: &str = "Cacofone";
/// How often the songs of the station are looked at.
const POLL: Duration = Duration::from_millis(250);
/// How often the renderer's position is read to measure the lag.
const LAG_POLL: Duration = Duration::from_millis(250);
/// How long a station may take to say what its first song is, before the renderer is told
/// about the station without one.
const FIRST_SONG_WAIT: Duration = Duration::from_millis(1500);

/// How the renderer is told about a new station (see the module).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HandoffMode {
    /// The renderer is not told: it shows `Cacofone`.
    Off,
    /// The new station is started afresh on the renderer.
    FreshStart,
    /// The renderer is given the stream again as its next stream, for the station and for each
    /// song.
    #[default]
    Gapless,
}

/// How a session plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PcmOptions {
    /// The audio that is wanted from a station before it is played or switched to.
    pub prefill: Duration,
    /// How long a station may take to fill that, before it is given up.
    pub load_limit: Duration,
    /// The relay.
    pub relay: RelayOptions,
    /// How the renderer is told about a new station.
    pub handoff: HandoffMode,
}

/// The buffer that the station fills: the one that is given, played from where it is, or a new
/// one that is started.
fn open_live(
    existing: Option<&Arc<Live>>,
    station: &Station,
    options: &PcmOptions,
    max_format: OutputFormat,
    format: OutputFormat,
) -> Arc<Live> {
    if let Some(live) = existing {
        // whatever it holds is played, and the buffer waits for the first audio if empty
        live.release();
        return Arc::clone(live);
    }
    Arc::new(Live::start(
        &station.url,
        options.live_config(if options.handoff == HandoffMode::Off {
            max_format
        } else {
            format
        }),
    ))
}

impl PcmOptions {
    /// A buffer of a station in this fixed format, of the length that is asked for.
    fn live_config(&self, format: OutputFormat) -> LiveConfig {
        self.sized(LiveConfig::new(format, self.prefill))
    }

    fn sized(&self, config: LiveConfig) -> LiveConfig {
        match self.relay.buffer {
            Some(buffer) => LiveConfig {
                prefill: config.prefill.min(buffer),
                ..config.with_capacity(buffer)
            },
            None => config,
        }
    }
}

impl Default for PcmOptions {
    fn default() -> PcmOptions {
        PcmOptions {
            prefill: Duration::from_secs(2),
            load_limit: crate::limits::STATION_START,
            relay: RelayOptions::default(),
            handoff: HandoffMode::default(),
        }
    }
}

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

/// What a renderer is sent: the best format it takes, and for a device of this computer the exact
/// modes it opens (empty for a speaker).
#[derive(Debug, Clone, Copy)]
struct Target {
    max_format: OutputFormat,
    modes: ModeSet,
}

/// What a session writes down about its renderer as it goes: who it is, and the memory that
/// keeps what is found out.
#[derive(Clone)]
struct Learning {
    uuid: String,
    caps: FormatCaps,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The station the renderer is told about.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Named {
    name: String,
    logo: Option<String>,
    /// What the audio is: shown by renderers that show the format.
    audio: Option<AudioInfo>,
    /// The MIME type the stream is announced as.
    mime: &'static str,
}

impl Named {
    fn of(
        station: &Station,
        handoff: HandoffMode,
        format: OutputFormat,
        mime: &'static str,
    ) -> Named {
        if handoff != HandoffMode::Off {
            Named {
                name: station.name.clone(),
                logo: station.logo.clone(),
                audio: Some(audio_of(format)),
                mime,
            }
        } else {
            Named::generic(format, mime)
        }
    }

    fn generic(format: OutputFormat, mime: &'static str) -> Named {
        Named {
            name: STREAM_TITLE.to_string(),
            logo: None,
            audio: Some(audio_of(format)),
            mime,
        }
    }

    fn meta<'a>(&'a self, track: Option<&'a TrackInfo>) -> StreamMeta<'a> {
        StreamMeta {
            station: &self.name,
            logo: self.logo.as_deref(),
            mime: Some(self.mime),
            track,
            audio: self.audio,
        }
    }
}

/// What the session and the tasks that belong to it share.
struct Told {
    /// The station the renderer was told about last.
    named: Mutex<Named>,
    /// The song it was told about last.
    song: Mutex<Option<TrackInfo>>,
    /// Whether the renderer takes a next address. It is given up for good when it does not.
    handoffs: AtomicBool,
    /// Where on the stream's clock the renderer was last started afresh: it played nothing of
    /// what came before, whatever lag it had.
    started_at: Mutex<Duration>,
}

/// A renderer that is being played to through one stream. Dropping it ends the stream.
pub struct PcmSession {
    relay: Arc<PcmRelay>,
    transport: AvTransport,
    lag: Arc<Mutex<LagTracker>>,
    told: Arc<Told>,
    tasks: Vec<JoinHandle<()>>,
    options: PcmOptions,
    /// The best format the renderer takes: a station is sent in its own, up to this.
    max_format: Arc<Mutex<OutputFormat>>,
    /// The exact modes of a device of this computer; empty for a speaker.
    modes: ModeSet,
}

/// The MIME type to send WAV as to a renderer: `audio/wav`, unless the renderer lists only
/// `audio/x-wav`, which it then does not recognise otherwise (a television never asks for the
/// stream).
pub(crate) fn wav_mime(sink: &[String]) -> &'static str {
    let lists = |wanted: &str| sink.iter().any(|m| m == wanted);
    if lists("audio/x-wav") && !lists("audio/wav") && !lists("*") && !lists("audio/*") {
        "audio/x-wav"
    } else {
        "audio/wav"
    }
}

/// A renderer that closes its connection within seconds of getting it, without ever having
/// played, does not take the format that it was sent: from then on it is sent less. The cap is
/// kept for the next start (see [`FormatCaps::take_changed`]).
async fn watch_format(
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
        tokio::time::sleep(LAG_POLL).await;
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
        if played || state == TransportState::Playing || since.elapsed() > SETTLED {
            continue;
        }
        let Some(lower) = below(format) else { continue };
        let merged = learning.caps.learn_cap(&learning.uuid, lower);
        *lock(&cap) = merged;
        tracing::debug!(format = %format.label(), cap = %merged.label(), "session: the renderer dropped the stream without playing it: it is sent less from now on");
    }
}

/// Whether a renderer says it plays WAV (or does not say what it plays).
pub(crate) fn takes_wav(sink: &[String]) -> bool {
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
            // the song is not known yet: the renderer is told it at the next song
            let named = Named::of(station, options.handoff, format, mime);
            let mut relay_options = options.relay;
            relay_options.silence_first = true;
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
            let played = match start_while_filling(attempt, fill).await {
                Some(played) => played,
                None => {
                    // the station did not fill in time: it is down
                    self.transport.stop_in_background();
                    return Err(StreamError::Timeout.into());
                }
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
                        None,
                        Target { max_format, modes },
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

/// Reads the position of the renderer and sets it against what the relay has sent.
async fn poll_lag(transport: AvTransport, meter: Meter, lag: Arc<Mutex<LagTracker>>) {
    let mut connection = meter.connections();
    loop {
        tokio::time::sleep(LAG_POLL).await;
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
async fn watch_songs(relay: Arc<PcmRelay>, transport: AvTransport, told: Arc<Told>) {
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

impl PcmSession {
    fn new(
        relay: Arc<PcmRelay>,
        transport: AvTransport,
        options: PcmOptions,
        named: Named,
        song: Option<TrackInfo>,
        target: Target,
        learning: Option<Learning>,
    ) -> PcmSession {
        let Target { max_format, modes } = target;
        let max_format = Arc::new(Mutex::new(max_format));
        let lag = Arc::new(Mutex::new(LagTracker::new()));
        let told = Arc::new(Told {
            named: Mutex::new(named),
            song: Mutex::new(song),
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
            None,
            Target {
                max_format: OutputFormat::HI_RES,
                modes: ModeSet::default(),
            },
            Some(Learning {
                uuid: String::new(),
                caps: FormatCaps::new(),
            }),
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

    /// The buffer of the station that is sent now.
    pub fn live(&self) -> Arc<Live> {
        self.relay.current()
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

    /// How much audio has been sent on the renderer's connection, silence included.
    pub fn sent(&self) -> Duration {
        self.relay.sent()
    }

    /// How many times the renderer has connected.
    pub fn connections(&self) -> u64 {
        self.relay.connections()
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
        let named = Named::of(
            station,
            HandoffMode::FreshStart,
            live.format().unwrap_or(self.format()),
            self.options.relay.mime,
        );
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

    /// Tells the renderer the next address, with the details of the station that is to play.
    /// When the renderer refuses, hand-offs are given up and the stream goes over by itself.
    async fn announce(&self, station: &Station, live: &Live) {
        let named = Named::of(
            station,
            HandoffMode::Gapless,
            live.format().unwrap_or(self.format()),
            self.options.relay.mime,
        );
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
        let named = lock(&self.told.named).clone();
        let song = lock(&self.told.song).clone();
        let started = self
            .transport
            .start_stream(
                &self.relay.fresh_url(),
                &named.meta(song.as_ref()),
                Some(self.relay.meter()),
                Budget::start(),
            )
            .await;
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
        let named = lock(&self.told.named).clone();
        let song = lock(&self.told.song).clone();
        self.transport
            .start_stream(
                &self.relay.fresh_url(),
                &named.meta(song.as_ref()),
                Some(self.relay.meter()),
                Budget::start(),
            )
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

/// The format of a stream's first connection: what the playlist recorded for the station, up to
/// `max`. A station with no recorded quality is taken as CD quality.
fn first_format(station: &Station, max: OutputFormat, modes: ModeSet) -> OutputFormat {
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
/// starting is waited for no more.
async fn start_while_filling<T>(
    attempt: impl std::future::Future<Output = T>,
    fill: impl std::future::Future<Output = bool>,
) -> Option<T> {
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
            result = &mut attempt, if played.is_none() => played = Some(result),
        }
        if filled && played.is_some() {
            return played;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sink(types: &[&str]) -> Vec<String> {
        types.iter().map(|t| t.to_string()).collect()
    }

    #[test]
    fn a_renderer_that_lists_only_x_wav_is_sent_x_wav() {
        // a television
        let tv = sink(&["audio/l16", "audio/mpeg", "audio/x-wav", "audio/x-flac"]);
        assert_eq!(wav_mime(&tv), "audio/x-wav");
        assert!(takes_wav(&tv));
    }

    #[test]
    fn a_renderer_that_lists_wav_or_nothing_is_sent_audio_wav() {
        // two common renderers list both; one that says nothing is not guessed about
        for types in [&["audio/wav", "audio/x-wav"][..], &["audio/wav"], &[]] {
            assert_eq!(wav_mime(&sink(types)), "audio/wav", "{types:?}");
        }
    }

    #[test]
    fn the_cushion_is_what_waits_here_and_what_the_renderer_holds() {
        let secs = Duration::from_secs;
        assert_eq!(cushion(secs(1), secs(7), secs(60)), secs(8));
        // at the start the renderer has been sent less than its lag
        assert_eq!(cushion(secs(5), secs(8), secs(3)), secs(8));
        // nothing waits and nothing is held
        assert_eq!(
            cushion(Duration::ZERO, Duration::ZERO, secs(60)),
            Duration::ZERO
        );
    }
}
