//! A station, fetched and decoded as it plays, into a buffer of PCM that is ready to send.
//!
//! [`Live::start`] connects to the station, decodes what it sends (see `PcmDecoder`) to the
//! output format and fills a `Fifo` with it. If the station drops, it connects again with a
//! growing wait between tries; the buffer is not closed, so whoever reads it can send silence
//! meanwhile and take up the audio when it returns.

use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use hyper::body::Bytes;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::background;
use super::client::StreamClient;
use super::decode::{PcmDecoder, SourceFormat};
use super::fifo::{Chunk, Fifo};
use super::pcm::{ModeSet, OutputFormat};
use super::tags::TrackInfo;

/// What a station is decoded to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatPolicy {
    /// Always this: a station of another rate is resampled.
    Fixed(OutputFormat),
    /// The station's own rate and depth, as far as `max` allows (see
    /// `OutputFormat::native`); known once the station has sent its first audio.
    Native {
        /// The best format the renderer takes.
        max: OutputFormat,
        /// The exact modes of a device of this computer; empty for a speaker.
        modes: ModeSet,
    },
}

/// How a station is buffered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveConfig {
    /// What it is decoded to.
    pub policy: FormatPolicy,
    /// The audio that is wanted before the stream is ready to be sent.
    pub prefill: Duration,
    /// The most that is held; the station waits when it is reached.
    pub capacity: Duration,
}

impl LiveConfig {
    /// Like [`new`](Self::new), with the station sent in its own format, up to `max`.
    pub(crate) fn native(max: OutputFormat, modes: ModeSet, prefill: Duration) -> LiveConfig {
        LiveConfig {
            policy: FormatPolicy::Native { max, modes },
            ..LiveConfig::new(max, prefill)
        }
    }

    /// The same, holding `capacity` at most.
    pub fn with_capacity(mut self, capacity: Duration) -> LiveConfig {
        self.capacity = capacity;
        self
    }

    /// A buffer that is ready at `prefill` and holds four times as much (at least two seconds).
    pub fn new(format: OutputFormat, prefill: Duration) -> LiveConfig {
        LiveConfig {
            policy: FormatPolicy::Fixed(format),
            prefill,
            capacity: (prefill * 4).max(Duration::from_secs(2)),
        }
    }
}

/// How a station's buffer is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveStatus {
    /// Audio that is waiting to be sent.
    pub buffered: Duration,
    /// The audio that makes the buffer ready.
    pub prefill: Duration,
    /// The most that is held (a renderer may hold more of it on top).
    pub capacity: Duration,
    /// What the station sends, once it has said.
    pub source: Option<SourceFormat>,
    /// How long no audio has come from the station; `None` while it is coming.
    pub silent_for: Option<Duration>,
}

impl LiveStatus {
    /// How full the buffer is, in percent of what makes it ready: a multiple of ten, rounded
    /// up, so that anything in the buffer reads at least 10, and at most 100.
    pub fn percent(&self) -> u8 {
        let wanted = self.prefill.as_millis();
        if wanted == 0 {
            return 100;
        }
        let tens = (self.buffered.as_millis() * 10).div_ceil(wanted).min(10);
        u8::try_from(tens * 10).unwrap_or(100)
    }

    /// How full the buffer is of everything it can hold, in percent (1 to 100 when anything is
    /// in it). Unlike [`percent`](Self::percent) it keeps telling after the buffer is ready.
    pub fn fullness(&self) -> u8 {
        let capacity = self.capacity.as_millis().max(1);
        let held = (self.buffered.as_millis() * 100)
            .div_ceil(capacity)
            .min(100);
        u8::try_from(held).unwrap_or(100)
    }

    /// Whether enough audio is waiting to start sending it.
    #[cfg(test)]
    pub(crate) fn is_ready(&self) -> bool {
        self.buffered >= self.prefill
    }
}

#[derive(Debug)]
struct Shared {
    source: Mutex<Option<SourceFormat>>,
    /// What the station is decoded to, once it is known.
    format: Mutex<Option<OutputFormat>>,
    /// The song the station announced last (decoded, not yet necessarily sent).
    track: Mutex<Option<TrackInfo>>,
    /// When audio last arrived: milliseconds since `since`; `u64::MAX` when none has.
    last_audio: AtomicU64,
    since: Instant,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A station that is being fetched and decoded. Dropping it stops everything.
#[derive(Debug)]
pub struct Live {
    fifo: Arc<Fifo>,
    shared: Arc<Shared>,
    config: LiveConfig,
    task: Option<JoinHandle<()>>,
    released: AtomicBool,
    paused: AtomicBool,
}

impl Live {
    /// Starts fetching `url`. Returns at once; the buffer fills in the background.
    pub fn start(url: &str, config: LiveConfig) -> Live {
        let fifo = Fifo::new();
        let shared = Arc::new(Shared {
            source: Mutex::new(None),
            format: Mutex::new(match config.policy {
                FormatPolicy::Fixed(format) => Some(format),
                FormatPolicy::Native { .. } => None,
            }),
            track: Mutex::new(None),
            last_audio: AtomicU64::new(u64::MAX),
            since: Instant::now(),
        });
        let task = tokio::spawn(run(
            url.to_string(),
            config,
            Arc::clone(&fifo),
            Arc::clone(&shared),
        ));
        Live {
            fifo,
            shared,
            config,
            task: Some(task),
            released: AtomicBool::new(false),
            paused: AtomicBool::new(false),
        }
    }

    /// A buffer that nothing fetches into: whoever holds it fills it. For tests of what reads
    /// the buffer.
    pub fn detached(config: LiveConfig) -> Live {
        Live {
            fifo: Fifo::new(),
            shared: Arc::new(Shared {
                source: Mutex::new(None),
                format: Mutex::new(match config.policy {
                    FormatPolicy::Fixed(format) => Some(format),
                    FormatPolicy::Native { .. } => None,
                }),
                track: Mutex::new(None),
                last_audio: AtomicU64::new(u64::MAX),
                since: Instant::now(),
            }),
            config,
            task: None,
            released: AtomicBool::new(false),
            paused: AtomicBool::new(false),
        }
    }

    /// The station names this song, as if it was decoded now. For tests of what reads it.
    #[cfg(test)]
    pub(crate) fn announce_track(&self, track: TrackInfo) {
        *lock(&self.shared.track) = Some(track);
    }

    /// The song the station announced last, when it named one: it is known when it is decoded,
    /// which is some seconds before it is sent.
    pub(crate) fn latest_track(&self) -> Option<TrackInfo> {
        lock(&self.shared.track).clone()
    }

    /// Waits for the station to name a song, for at most `limit` (a station that names none
    /// costs the wait). A song that is there already is returned at once.
    pub(crate) async fn wait_for_track(&self, limit: Duration) -> Option<TrackInfo> {
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            if let Some(track) = self.latest_track() {
                return Some(track);
            }
            if tokio::time::Instant::now() >= deadline {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Notes that audio has just arrived. Only for a detached buffer.
    #[cfg(test)]
    pub(crate) fn note_audio(&self) {
        let millis = self.shared.since.elapsed().as_millis() as u64;
        self.shared.last_audio.store(millis, Ordering::Relaxed);
    }

    /// The buffer the audio is taken from.
    pub(crate) fn fifo(&self) -> &Arc<Fifo> {
        &self.fifo
    }

    /// What the station is decoded to: known at once for a fixed format, and when the first audio
    /// has come for the station's own.
    pub fn format(&self) -> Option<OutputFormat> {
        *lock(&self.shared.format)
    }

    /// How the buffer is doing.
    pub fn status(&self) -> LiveStatus {
        let last = self.shared.last_audio.load(Ordering::Relaxed);
        let since_start = self.shared.since.elapsed();
        let silent_for = if last == u64::MAX {
            Some(since_start)
        } else {
            let silence = since_start.saturating_sub(Duration::from_millis(last));
            (silence > SILENCE).then_some(silence)
        };
        LiveStatus {
            buffered: self.fifo.buffered(),
            prefill: self.config.prefill,
            capacity: self.config.capacity,
            source: *lock(&self.shared.source),
            silent_for,
        }
    }

    /// Nobody is fed from this buffer now (a pause): the station goes on filling it, and when it
    /// is full its oldest block is dropped.
    pub fn pause(&self) {
        self.paused.store(true, Ordering::SeqCst);
        self.fifo.set_dropping(true);
    }

    /// Feeding goes on from the oldest block that is left.
    pub fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
        self.fifo.set_dropping(false);
        self.fifo.wake();
    }

    /// Whether the buffer is paused (see [`Live::pause`]).
    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    /// Declares the buffer ready, however full it is: whoever waits for it stops waiting.
    pub fn release(&self) {
        self.released.store(true, Ordering::SeqCst);
        self.fifo.wake();
    }

    /// Whether the buffer is ready now: full enough, or released with something in it.
    pub(crate) fn is_ready(&self) -> bool {
        self.fifo.buffered() >= self.config.prefill
            || (self.released.load(Ordering::SeqCst) && !self.fifo.is_empty())
    }

    /// Waits until the buffer is ready (full enough, or released), or `limit` has passed. Says
    /// whether it is ready. A released buffer with nothing in it waits for the first audio.
    pub(crate) async fn wait_until_ready(&self, limit: Duration) -> bool {
        let ready = async {
            loop {
                if self.is_ready() {
                    return;
                }
                self.fifo.wait_for_change().await;
            }
        };
        tokio::time::timeout(limit, ready).await.is_ok()
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
        self.fifo.close();
    }
}

/// No audio for this long counts as silence from the station.
const SILENCE: Duration = Duration::from_millis(1500);
/// The longest wait between two tries to connect.
const MAX_BACKOFF: Duration = Duration::from_secs(10);

async fn run(url: String, config: LiveConfig, fifo: Arc<Fifo>, shared: Arc<Shared>) {
    let Ok(client) = StreamClient::new() else {
        tracing::debug!("live: no client");
        return;
    };
    let mut backoff = Duration::from_secs(1);
    while !fifo.is_closed() {
        match client.get(&url).await {
            Ok(response) => {
                tracing::debug!(%url, "live: connected");
                let mime = response.content_type.clone();
                let extension = response
                    .url
                    .path()
                    .rsplit('.')
                    .next()
                    .filter(|e| e.len() <= 5 && !e.contains('/'))
                    .map(str::to_string);
                let got_audio = connection(response, mime, extension, config, &fifo, &shared).await;
                if got_audio {
                    backoff = Duration::from_secs(1);
                }
            }
            Err(error) => tracing::debug!(%url, %error, "live: could not connect"),
        }
        if fifo.is_closed() {
            break;
        }
        tracing::debug!(%url, ?backoff, "live: the station is gone, trying again");
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

struct ChannelReader {
    receiver: Mutex<mpsc::Receiver<Bytes>>,
    current: Bytes,
}

impl Read for ChannelReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        while self.current.is_empty() {
            let next = lock(&self.receiver).blocking_recv();
            match next {
                Some(bytes) => self.current = bytes,
                None => return Ok(0),
            }
        }
        let n = buf.len().min(self.current.len());
        buf[..n].copy_from_slice(&self.current[..n]);
        self.current = self.current.slice(n..);
        Ok(n)
    }
}

/// The format of what is sent on: the one the station had before, when it comes back, else the
/// one the policy gives for what the station sends.
fn format_for(
    known: Option<OutputFormat>,
    policy: FormatPolicy,
    source: SourceFormat,
) -> OutputFormat {
    known.unwrap_or_else(|| match policy {
        FormatPolicy::Native { max, modes } => {
            OutputFormat::native_in(source.rate, source.bits, max, modes)
        }
        FormatPolicy::Fixed(format) => format,
    })
}

/// Decodes what comes over the channel and puts it in the buffer, until the stream or the buffer
/// ends. Runs on a thread of its own. Says whether any audio came.
fn decode_into(
    reader: ChannelReader,
    mime: Option<&str>,
    extension: Option<&str>,
    config: LiveConfig,
    fifo: &Fifo,
    shared: &Shared,
    handle: &tokio::runtime::Handle,
) -> bool {
    // a station that comes back keeps the format it had: what the renderer was told stays true
    let known = *lock(&shared.format);
    let policy = config.policy;
    let mut decoder = match PcmDecoder::new(reader, mime, extension, |source| {
        format_for(known, policy, source).rate
    }) {
        Ok(decoder) => decoder,
        Err(error) => {
            tracing::debug!(%error, "live: the stream cannot be decoded");
            return false;
        }
    };
    *lock(&shared.source) = Some(decoder.source());
    let format = format_for(known, policy, decoder.source());
    *lock(&shared.format) = Some(format);
    let mut got_audio = false;
    loop {
        let block = match decoder.next_block() {
            Ok(Some(block)) => block,
            Ok(None) => break,
            Err(error) => {
                tracing::debug!(%error, "live: decoding stopped");
                break;
            }
        };
        *lock(&shared.source) = Some(decoder.source());
        let block_track = block.track.clone().filter(|t| !t.is_empty());
        let frames = block.samples.len() / 2;
        let mut bytes = Vec::with_capacity(frames * format.frame_bytes());
        format.encode(&block.samples, &mut bytes);
        let chunk = Chunk {
            duration: Duration::from_secs_f64(frames as f64 / f64::from(format.rate)),
            bytes,
            track: block.track.map(Arc::new),
        };
        got_audio = true;
        if let Some(track) = &block_track {
            *lock(&shared.track) = Some(track.clone());
        }
        let millis = shared.since.elapsed().as_millis() as u64;
        shared.last_audio.store(millis, Ordering::Relaxed);
        if !handle.block_on(fifo.push(chunk, config.capacity)) {
            break;
        }
    }
    got_audio
}

/// One connection to the station, until it ends. Says whether any audio came from it.
async fn connection(
    mut response: super::client::StreamResponse,
    mime: Option<String>,
    extension: Option<String>,
    config: LiveConfig,
    fifo: &Arc<Fifo>,
    shared: &Arc<Shared>,
) -> bool {
    let (sender, receiver) = mpsc::channel::<Bytes>(64);
    let pump = tokio::spawn(async move {
        while let Ok(Some(bytes)) = response.chunk().await {
            if sender.send(bytes).await.is_err() {
                break;
            }
        }
    });
    let handle = tokio::runtime::Handle::current();
    let fifo = Arc::clone(fifo);
    let shared = Arc::clone(shared);
    let (done, finished) = tokio::sync::oneshot::channel();
    // a thread of its own, not the blocking pool: its priority is lowered, and the pool's
    // threads are reused for other work
    let spawned = std::thread::Builder::new()
        .name("stream-decode".into())
        .spawn(move || {
            background::lower_priority();
            let reader = ChannelReader {
                receiver: Mutex::new(receiver),
                current: Bytes::new(),
            };
            let got_audio = decode_into(
                reader,
                mime.as_deref(),
                extension.as_deref(),
                config,
                &fifo,
                &shared,
                &handle,
            );
            let _ = done.send(got_audio);
        });
    let got_audio = match spawned {
        Ok(_) => finished.await.unwrap_or(false),
        Err(_) => false,
    };
    pump.abort();
    got_audio
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(buffered_ms: u64) -> LiveStatus {
        LiveStatus {
            buffered: Duration::from_millis(buffered_ms),
            prefill: Duration::from_secs(5),
            capacity: Duration::from_secs(20),
            source: None,
            silent_for: None,
        }
    }

    #[test]
    fn the_percentage_is_a_multiple_of_ten_rounded_up() {
        for (held, shown) in [
            (0, 0),
            (40, 10),
            (500, 10),
            (510, 20),
            (2850, 60),
            (4500, 90),
            (4510, 100),
            (9000, 100),
        ] {
            assert_eq!(status(held).percent(), shown, "{held} ms");
        }
    }

    #[test]
    fn fullness_is_measured_against_what_the_buffer_holds() {
        assert_eq!(status(0).fullness(), 0);
        assert_eq!(status(5000).fullness(), 25);
        assert_eq!(status(10_000).fullness(), 50);
        assert_eq!(status(30_000).fullness(), 100);
    }

    #[test]
    fn a_buffer_that_needs_nothing_is_full() {
        let status = LiveStatus {
            prefill: Duration::ZERO,
            ..status(0)
        };
        assert_eq!(status.percent(), 100);
        assert!(status.is_ready());
    }

    #[tokio::test]
    async fn a_released_buffer_is_ready_as_soon_as_it_has_audio() {
        let live = Live::detached(LiveConfig::new(
            OutputFormat::HI_RES,
            Duration::from_secs(5),
        ));
        assert!(!live.wait_until_ready(Duration::from_millis(100)).await);
        live.release();
        // released but empty: it still waits for the first audio
        assert!(!live.wait_until_ready(Duration::from_millis(100)).await);
        live.fifo()
            .push(
                Chunk {
                    bytes: vec![0; 6],
                    duration: Duration::from_millis(1),
                    track: None,
                },
                Duration::from_secs(60),
            )
            .await;
        assert!(live.wait_until_ready(Duration::from_millis(500)).await);
    }
}
