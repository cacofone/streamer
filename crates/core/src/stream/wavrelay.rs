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

use std::net::IpAddr;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use tokio::net::UdpSocket;

use tokio::sync::Notify;

use tokio::task::{JoinHandle, JoinSet};

use super::StreamError;

use super::live::{Live, LiveStatus};

use super::pcm::OutputFormat;

use super::tags::TrackInfo;

mod carrier;
mod feed;
mod http;
mod pipe;
mod serve;

use carrier::*;
use feed::*;
use http::HttpCarrier;
pub use pipe::PipeHub;
use serve::*;

/// The port tried first, so that the address is the same after a restart.
pub(crate) const DEFAULT_PORT: u16 = 49173;

/// The path of the stream.
pub(crate) const STREAM_PATH: &str = "/stream.wav";

/// What the stream says about itself: no seeking; live (it grows at the start and at the end:
/// `s0` and `sN` increasing), streaming and background transfer, stalling allowed, DLNA 1.5. The
/// response and the metadata given to the renderer say the same.
pub(crate) const LIVE_FEATURES: &str =
    "DLNA.ORG_OP=00;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=0d700000000000000000000000000000";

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
    /// Whether a new connection is served at once, without waiting for the buffer: it is sent
    /// silence until the station has filled the buffer, and then the station, in the same
    /// stream. The renderer loads and starts while the station is filling.
    pub silence_first: bool,
    /// The MIME type the stream is served as: `audio/wav`, or `audio/x-wav` for a renderer that
    /// lists only that one (some televisions).
    pub mime: &'static str,
    /// The length of the station's buffer, when it is not the default (four times the prefill).
    pub buffer: Option<Duration>,
}

impl Default for RelayOptions {
    fn default() -> RelayOptions {
        RelayOptions {
            port: DEFAULT_PORT,
            silence_after: Duration::from_secs(2),
            ready_limit: Duration::from_secs(15),
            silence_first: false,
            mime: "audio/wav",
            buffer: None,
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
    /// The next new connection goes on with the buffer as it is, where it would drop it.
    keep: AtomicBool,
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
        let carrier = HttpCarrier::bind(address, options.port).await?;
        Self::start_with(Box::new(carrier), live, options)
    }

    /// Serves a device of this computer: its connections come through `pipes`, in memory.
    pub(crate) fn start_pipe(
        pipes: &PipeHub,
        live: Arc<Live>,
        options: RelayOptions,
    ) -> Result<PcmRelay, StreamError> {
        Self::start_with(Box::new(pipes.carrier()), live, options)
    }

    /// Serves what `carrier` takes in, with `live` as the first source.
    pub(crate) fn start_with(
        carrier: Box<dyn Carrier>,
        live: Arc<Live>,
        options: RelayOptions,
    ) -> Result<PcmRelay, StreamError> {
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
            keep: AtomicBool::new(false),
        });
        let url = carrier.url();
        let task = tokio::spawn(accept(carrier, Arc::clone(&shared)));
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

    /// The next new connection is sent what the buffer holds, oldest first, instead of the
    /// buffer being dropped as old (a resume).
    pub(crate) fn keep_buffer_for_next_connection(&self) {
        self.shared.keep.store(true, Ordering::SeqCst);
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

#[cfg(test)]
mod tests;
