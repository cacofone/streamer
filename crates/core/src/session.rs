//! Playing stations on a renderer through one endless stream.
//!
//! A [`PcmSession`] gives a renderer one stream: this computer decodes every station and serves
//! it as WAV (see [`PcmRelay`]). A new station is fetched and decoded behind the one that plays,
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

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use tokio::task::JoinHandle;

use crate::playlist::Station;
use crate::renderer::{PlayError, Renderer};
use crate::stream::StreamError;
use crate::stream::lag::LagTracker;
use crate::stream::live::{Live, LiveConfig, LiveStatus};
use crate::stream::pcm::OutputFormat;
use crate::stream::probe::Container;
use crate::stream::tags::TrackInfo;
use crate::stream::wavrelay::{Cut, Meter, PcmRelay, RelayOptions, Spliced};
use crate::upnp::{AudioInfo, AvTransport, ControlError, PlayTiming, StreamMeta, TransportState};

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
pub const STREAM_TITLE: &str = "Cacofone";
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
    /// Whether a station that the renderer can play as it is (it lists the container of the
    /// stream) is simply given to it: the renderer fetches the stream itself, and this computer
    /// does nothing for it. Everything else goes through this computer.
    pub direct: bool,
}

impl Default for PcmOptions {
    fn default() -> PcmOptions {
        PcmOptions {
            prefill: Duration::from_secs(5),
            load_limit: Duration::from_secs(15),
            relay: RelayOptions::default(),
            handoff: HandoffMode::default(),
            direct: true,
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
}

/// The MIME type to send WAV as to a renderer: `audio/wav`, unless the renderer lists only
/// `audio/x-wav`, which it then does not recognise otherwise (a television never asks for the
/// stream).
pub fn wav_mime(sink: &[String]) -> &'static str {
    let lists = |wanted: &str| sink.iter().any(|m| m == wanted);
    if lists("audio/x-wav") && !lists("audio/wav") && !lists("*") && !lists("audio/*") {
        "audio/x-wav"
    } else {
        "audio/wav"
    }
}

/// What was found out about a renderer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Learned {
    /// The best format it plays; none is known.
    cap: Option<OutputFormat>,
    /// Whether it plays an `https` address it is given.
    https: bool,
}

impl Default for Learned {
    fn default() -> Learned {
        Learned {
            cap: None,
            https: true,
        }
    }
}

/// What each renderer (by its uuid) was found to take, and which of these are new.
#[derive(Default)]
struct Caps {
    known: HashMap<String, Learned>,
    changed: Vec<String>,
}

fn caps() -> &'static Mutex<Caps> {
    static CAPS: OnceLock<Mutex<Caps>> = OnceLock::new();
    CAPS.get_or_init(Mutex::default)
}

/// Tells what the configuration file says renderers take (renderer uuid, the best format that
/// is known, whether `https` addresses are played).
pub fn seed_format_caps(known: impl IntoIterator<Item = (String, Option<OutputFormat>, bool)>) {
    lock(caps()).known.extend(
        known
            .into_iter()
            .map(|(uuid, cap, https)| (uuid, Learned { cap, https })),
    );
}

/// What was found out since the last call, to be written to the configuration file.
pub fn take_changed_format_caps() -> Vec<(String, Option<OutputFormat>, bool)> {
    let mut caps = lock(caps());
    let changed = std::mem::take(&mut caps.changed);
    changed
        .into_iter()
        .filter_map(|uuid| caps.known.get(&uuid).map(|l| (uuid, l.cap, l.https)))
        .collect()
}

/// What a renderer is known to play at most.
fn format_cap(uuid: &str) -> Option<OutputFormat> {
    lock(caps()).known.get(uuid).and_then(|l| l.cap)
}

/// The limit that was found for a renderer, to be shown: the best format it was found to take, when that is less
/// than the best there is.
pub fn format_limit(uuid: &str) -> Option<OutputFormat> {
    format_cap(uuid)
}

/// Forgets the limit that was found for a renderer: the next start tries the best format again. It is written to
/// the configuration file with the other changes (see [`take_changed_format_caps`]).
pub fn forget_format_limit(uuid: &str) {
    let mut caps = lock(caps());
    if let Some(old) = caps.known.get(uuid).copied()
        && old.cap.is_some()
    {
        caps.known
            .insert(uuid.to_string(), Learned { cap: None, ..old });
        caps.changed.push(uuid.to_string());
    }
}

/// Whether a renderer is thought to play an `https` address that it is given.
fn takes_https(uuid: &str) -> bool {
    lock(caps()).known.get(uuid).is_none_or(|l| l.https)
}

/// Records that a renderer plays `cap` at most, if that is less than what is known.
fn learn_cap(uuid: &str, cap: OutputFormat) -> OutputFormat {
    let mut caps = lock(caps());
    let old = caps.known.get(uuid).copied().unwrap_or_default();
    let merged = match old.cap {
        Some(old) => OutputFormat {
            rate: old.rate.min(cap.rate),
            bits: old.bits.min(cap.bits),
        },
        None => cap,
    };
    if old.cap != Some(merged) {
        caps.known.insert(
            uuid.to_string(),
            Learned {
                cap: Some(merged),
                ..old
            },
        );
        caps.changed.push(uuid.to_string());
    }
    merged
}

/// Records that a renderer does not play an `https` address that it is given.
fn learn_no_https(uuid: &str) {
    let mut caps = lock(caps());
    let old = caps.known.get(uuid).copied().unwrap_or_default();
    if old.https {
        caps.known.insert(
            uuid.to_string(),
            Learned {
                https: false,
                ..old
            },
        );
        caps.changed.push(uuid.to_string());
    }
}

/// The step of [`OutputFormat::LADDER`] to start at for a renderer with this cap.
fn step_for(cap: Option<OutputFormat>) -> usize {
    cap.map_or(0, |cap| {
        OutputFormat::LADDER
            .iter()
            .position(|l| l.rate <= cap.rate && l.bits <= cap.bits)
            .unwrap_or(OutputFormat::LADDER.len() - 1)
    })
}

/// The best format on the ladder that is lower than `format` in rate or in depth.
fn below(format: OutputFormat) -> Option<OutputFormat> {
    OutputFormat::LADDER
        .iter()
        .copied()
        .find(|l| l.rate < format.rate || l.bits < format.bits)
}

/// A renderer that closes its connection within seconds of getting it, without ever having
/// played, does not take the format that it was sent: from then on it is sent less. The cap is
/// kept for the next start (see [`take_changed_format_caps`]).
async fn watch_format(
    meter: Meter,
    transport: AvTransport,
    uuid: String,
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
        let merged = learn_cap(&uuid, lower);
        *lock(&cap) = merged;
        tracing::debug!(format = %format.label(), cap = %merged.label(), "session: the renderer dropped the stream without playing it: it is sent less from now on");
    }
}

/// The step to try after `step` did not work, which sent `sent`: the first one below that changes
/// what is sent. None when `sent` is as low as the ladder goes.
fn lower_step(step: usize, sent: OutputFormat) -> Option<usize> {
    (step + 1..OutputFormat::LADDER.len()).find(|&i| {
        let next = OutputFormat::LADDER[i];
        next.rate < sent.rate || next.bits < sent.bits
    })
}

/// Whether a renderer says it plays WAV (or does not say what it plays).
pub fn takes_wav(sink: &[String]) -> bool {
    sink.is_empty()
        || sink.iter().any(|m| {
            matches!(
                m.as_str(),
                "audio/wav" | "audio/x-wav" | "audio/vnd.wave" | "audio/wave" | "*" | "audio/*"
            ) || m.starts_with("audio/l16")
        })
}

impl Renderer {
    /// Whether the renderer plays this station's stream as it is: the playlist says what the
    /// stream is, and the renderer lists a type for it. A station whose container is not known
    /// is not played directly.
    pub async fn plays_directly(&self, station: &Station) -> bool {
        let container = Container::from_label(station.container.as_deref().unwrap_or(""));
        if container == Container::Unknown {
            return false;
        }
        // a renderer that has refused an https address is not asked again
        if station.url.starts_with("https:") && !takes_https(&self.uuid) {
            return false;
        }
        let sink = self.supported_types().await;
        container
            .mime_types()
            .iter()
            .any(|mime| sink.iter().any(|m| m == mime))
    }

    /// Gives the renderer the station's own address, with its name and logo, and plays it. The
    /// renderer fetches the stream itself.
    pub async fn play_direct(&self, station: &Station) -> Result<(), PlayError> {
        let container = Container::from_label(station.container.as_deref().unwrap_or(""));
        let meta = StreamMeta {
            station: &station.name,
            logo: station.logo.as_deref(),
            mime: container.mime_types().first().copied(),
            track: None,
            audio: None,
        };
        // a renderer that is still stuck on an earlier stream would refuse this one as busy
        self.transport.release().await;
        let played = self
            .transport
            .play_stream_meta(&station.url, &meta, PlayTiming::default())
            .await;
        if let Err(error) = played {
            // 716: the renderer has no such resource: it cannot open an https address
            if station.url.starts_with("https:")
                && matches!(error, ControlError::Fault { code: 716, .. })
            {
                tracing::debug!("session: the renderer does not play an https address itself");
                learn_no_https(&self.uuid);
            }
            return Err(error.into());
        }
        Ok(())
    }

    /// What is sent to this renderer. Every renderer starts at 24-bit/192 kHz, which a hi-res renderer
    /// takes; there is no probing for lower rates yet.
    pub fn output_format(&self) -> OutputFormat {
        OutputFormat::HI_RES
    }

    /// Plays `station` on this renderer through a new session. `on_loading` is called with the
    /// station's buffer as soon as it exists, so that the caller can show how it fills.
    pub async fn start_pcm(
        &self,
        station: &Station,
        options: &PcmOptions,
        on_loading: &(dyn Fn(Arc<Live>) + Sync),
    ) -> Result<PcmSession, PlayError> {
        let sink = self.supported_types().await;
        let mime = wav_mime(&sink);
        let mut options = *options;
        options.relay.mime = mime;
        let options = &options;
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
        // What a renderer takes is not in its list of types, so it is found out: the best format
        // is tried first, and when the renderer does not start it, the next one down. What worked
        // is remembered for this renderer.
        // a renderer that is still stuck on an earlier stream would refuse this one as busy
        self.transport.release().await;
        let mut step = step_for(format_cap(&self.uuid));
        loop {
            let max_format = OutputFormat::LADDER[step];
            // A station is sent in its own format, because each connection has a header of its
            // own; without hand-offs the stream is one connection, and has one format.
            let config = if options.handoff == HandoffMode::Off {
                LiveConfig::new(max_format, options.prefill)
            } else {
                LiveConfig::native(max_format, options.prefill)
            };
            let live = Arc::new(Live::start(&station.url, config));
            on_loading(Arc::clone(&live));
            if !live.wait_until_ready(options.load_limit).await {
                return Err(StreamError::Timeout.into());
            }
            // what the renderer is told about the station, and its first song when it is known
            let format = live.format().unwrap_or(max_format);
            let named = Named::of(station, options.handoff, format, mime);
            // a song is told only when the renderer is told each new one: it would stay on the
            // screen of the renderer for the whole station
            let song = if options.handoff == HandoffMode::Gapless {
                live.wait_for_track(FIRST_SONG_WAIT).await
            } else {
                None
            };
            let lower = lower_step(step, format);
            let timing = PlayTiming {
                // a step that has a lower one behind it is not asked as long
                attempts: if lower.is_some() {
                    2
                } else {
                    PlayTiming::default().attempts
                },
                ..PlayTiming::default()
            };
            let relay = Arc::new(PcmRelay::start(address, live, options.relay).await?);
            let played = self
                .transport
                .play_stream_meta(relay.url(), &named.meta(song.as_ref()), timing)
                .await;
            match (played, lower) {
                (Ok(()), _) => {
                    return Ok(PcmSession::new(
                        relay,
                        self.transport.clone(),
                        *options,
                        named,
                        song,
                        max_format,
                        self.uuid.clone(),
                    ));
                }
                (Err(error), Some(next)) => {
                    tracing::debug!(%error, from = %format.label(), "player: the renderer would not play this format: trying a lower one");
                    drop(relay);
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    learn_cap(&self.uuid, OutputFormat::LADDER[next]);
                    step = next;
                }
                (Err(error), None) => return Err(error.into()),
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
        max_format: OutputFormat,
        uuid: String,
    ) -> PcmSession {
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
        tasks.push(tokio::spawn(watch_format(
            relay.meter(),
            transport.clone(),
            uuid,
            Arc::clone(&max_format),
        )));
        PcmSession {
            relay,
            transport,
            lag,
            told,
            tasks,
            options,
            max_format,
        }
    }

    /// A session with no renderer behind it, serving `live` on this computer's loopback
    /// address. For the tests of what is built on sessions.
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
            OutputFormat::HI_RES,
            String::new(),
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

    /// How much silence was sent because the station gave nothing.
    pub fn silence_sent(&self) -> Duration {
        self.relay.silence_sent()
    }

    /// How many times the renderer has connected.
    pub fn connections(&self) -> u64 {
        self.relay.connections()
    }

    /// Whether the renderer is told the station and each song as the next stream. It stops
    /// being so when a renderer refuses a next address.
    pub fn hands_off(&self) -> bool {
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
            .play_stream_meta(&url, &named.meta(None), PlayTiming::default())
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
        if own {
            LiveConfig::native(*lock(&self.max_format), self.options.prefill)
        } else {
            LiveConfig::new(self.format(), self.options.prefill)
        }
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
    pub async fn splice_now(&self, live: Arc<Live>) -> Switched {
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

    /// Plays on from the live point after a pause: the renderer is stopped and given a fresh
    /// address of the same stream, so that what waited in the buffers is not played.
    pub async fn restart(&self) -> Result<(), ControlError> {
        // the renderer may already be stopped
        let _ = self.transport.stop().await;
        self.relay.cancel_handoff();
        let named = lock(&self.told.named).clone();
        let song = lock(&self.told.song).clone();
        self.transport
            .play_stream_meta(
                &self.relay.fresh_url(),
                &named.meta(song.as_ref()),
                PlayTiming::default(),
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
    fn a_limit_that_was_found_can_be_forgotten_and_the_file_is_told() {
        let uuid = "forget-test-renderer";
        let limit = OutputFormat {
            rate: 48_000,
            bits: 24,
        };
        learn_cap(uuid, limit);
        assert_eq!(format_limit(uuid), Some(limit));
        lock(caps()).changed.clear();
        forget_format_limit(uuid);
        assert_eq!(format_limit(uuid), None);
        assert_eq!(step_for(format_limit(uuid)), 0);
        let changed: Vec<_> = take_changed_format_caps()
            .into_iter()
            .filter(|(id, ..)| id == uuid)
            .collect();
        assert_eq!(changed, vec![(uuid.to_string(), None, true)]);
        // nothing is written when there was no limit
        forget_format_limit(uuid);
        assert!(take_changed_format_caps().iter().all(|(id, ..)| id != uuid));
    }

    #[test]
    fn a_renderer_with_a_cap_starts_at_the_best_step_it_takes() {
        let cap = |rate, bits| Some(OutputFormat { rate, bits });
        assert_eq!(step_for(None), 0);
        assert_eq!(step_for(cap(48_000, 16)), 3);
        assert_eq!(step_for(cap(96_000, 24)), 1);
        assert_eq!(step_for(cap(44_100, 16)), 4);
        // what the ladder does not hold is taken down to the step below it
        assert_eq!(step_for(cap(48_000, 24)), 2);
    }

    #[test]
    fn what_is_learned_about_a_renderer_only_goes_down_and_is_reported_once() {
        let uuid = "test-learned-renderer";
        assert_eq!(format_cap(uuid), None);
        let first = learn_cap(uuid, OutputFormat::LADDER[1]);
        assert_eq!(first, OutputFormat::LADDER[1]);
        // a higher cap does not raise it
        assert_eq!(learn_cap(uuid, OutputFormat::LADDER[0]), first);
        let lower = learn_cap(uuid, OutputFormat::LADDER[3]);
        assert_eq!(lower, OutputFormat::LADDER[3]);
        let changed = take_changed_format_caps();
        assert!(changed.contains(&(uuid.to_string(), Some(OutputFormat::LADDER[3]), true)));
        assert!(take_changed_format_caps().iter().all(|(u, _, _)| u != uuid));
        assert_eq!(below(OutputFormat::HI_RES), Some(OutputFormat::LADDER[1]));
        assert_eq!(below(OutputFormat::LADDER[4]), None);
    }

    #[test]
    fn a_renderer_that_refused_an_https_address_is_not_asked_again_and_it_is_kept() {
        let uuid = "test-https-renderer";
        assert!(takes_https(uuid));
        learn_no_https(uuid);
        assert!(!takes_https(uuid));
        // the format found later does not bring it back
        learn_cap(uuid, OutputFormat::LADDER[3]);
        assert!(!takes_https(uuid));
        let changed = take_changed_format_caps();
        assert!(changed.contains(&(uuid.to_string(), Some(OutputFormat::LADDER[3]), false)));
    }

    #[test]
    fn the_format_steps_down_only_where_it_changes_what_is_sent() {
        let hi = OutputFormat::HI_RES;
        // from 24/192: 24/96 is next
        assert_eq!(lower_step(0, hi), Some(1));
        // a 16-bit/44.1 station has nothing below it
        assert_eq!(lower_step(0, OutputFormat::LADDER[4]), None);
        // a 16-bit/48 station does not change at 24/48, but at 44.1 kHz
        assert_eq!(lower_step(0, OutputFormat::LADDER[3]), Some(4));
        assert_eq!(lower_step(4, OutputFormat::LADDER[4]), None);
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
