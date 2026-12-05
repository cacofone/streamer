//! A small server on the local network that serves one converted stream to one renderer.
//!
//! The renderer is given the address of this server instead of the station's. When it connects,
//! the server fetches the station, converts the data on the way through, and passes it on. Only
//! the renderer's own address is served, only under a random path, and only this one station:
//! it is not a proxy for anything else.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::watch;
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::Instant;

use super::StreamError;
use super::client::StreamClient;
use super::fifo::{Chunk, Fifo};
use super::flac::FlacRewrapper;
use super::tags::TrackInfo;

const MAX_REQUEST: usize = 8 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// How a relayed stream is buffered.
///
/// A live station sends audio as fast as it plays, so the buffer is filled by waiting: nothing
/// is sent to the renderer before `prefill` of audio has arrived. That is also how much cushion
/// there is against a short drop of the station, which is bridged by reconnecting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BufferConfig {
    /// Audio to collect before the first byte goes to the renderer. Default 5 seconds.
    pub prefill: Duration,
    /// How far ahead of real time audio is sent to the renderer. The renderer gets this much in
    /// one go when it starts, and then audio at the speed it plays; what the relay holds back
    /// stays here, where a pause or a dropped station cannot drain it. Default 2 seconds.
    pub lead: Duration,
    /// The most audio held at a time. When it is reached, the station is not read until the
    /// renderer has taken some. Default 20 seconds.
    pub capacity: Duration,
    /// How long the station may stay silent, reconnecting, before the stream is ended.
    /// Default 30 seconds.
    pub give_up: Duration,
}

impl Default for BufferConfig {
    fn default() -> BufferConfig {
        BufferConfig::from_prefill_seconds(5)
    }
}

impl BufferConfig {
    /// A buffer that waits for this many seconds of audio, sends at most two seconds ahead of
    /// real time, and holds four times as much at most.
    pub fn from_prefill_seconds(seconds: u64) -> BufferConfig {
        BufferConfig {
            prefill: Duration::from_secs(seconds),
            lead: Duration::from_secs(seconds.min(2)),
            capacity: Duration::from_secs(seconds.saturating_mul(4)),
            give_up: Duration::from_secs(30),
        }
    }
}

/// What is done to the data on its way through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conversion {
    /// Nothing: the relay only gives the renderer a different address to ask.
    Passthrough,
    /// Ogg FLAC becomes plain FLAC, without changing the audio.
    OggFlacToFlac,
}

enum Converter {
    Pass,
    Flac(Box<FlacRewrapper>),
}

impl Converter {
    fn new(conversion: Conversion) -> Converter {
        match conversion {
            Conversion::Passthrough => Converter::Pass,
            Conversion::OggFlacToFlac => Converter::Flac(Box::default()),
        }
    }

    fn convert(&mut self, data: &[u8]) -> Result<Vec<u8>, StreamError> {
        match self {
            Converter::Pass => Ok(data.to_vec()),
            Converter::Flac(rewrapper) => rewrapper.push(data),
        }
    }
}

/// How full the buffer of a relayed stream is.
///
/// The cushion that protects against a gap is the audio held back by the relay plus the audio
/// that was sent ahead to the renderer (the lead). Its goal is the start delay of the buffer: when
/// that much is there, the buffer is full.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BufferStatus {
    /// Audio held back by the relay.
    pub held: Duration,
    /// Audio sent to the renderer ahead of what it has played.
    pub ahead: Duration,
    /// How much is wanted: the start delay of the buffer.
    pub target: Duration,
}

impl BufferStatus {
    /// All the audio between what the renderer plays now and what is not yet delivered.
    pub fn total(&self) -> Duration {
        self.held + self.ahead
    }

    /// How full the buffer is, in steps of 10, rounded up: 0, 10, 20, ... 90, 100. 81 to 90 read
    /// 90, 91 and more read 100. Only an empty buffer reads 0: any audio at all reads at least 10.
    pub fn percent(&self) -> u8 {
        if self.target.is_zero() {
            return 100;
        }
        let (total, target) = (self.total().as_micros(), self.target.as_micros());
        // total / target * 100, rounded up to a multiple of 10, in whole numbers so that exactly
        // 90 percent reads 90
        let steps = (total * 100).div_ceil(target * 10);
        u8::try_from((steps * 10).min(100)).unwrap_or(100)
    }
}

/// Pauses and resumes a relayed live stream. Cheap to clone; every clone controls the same relay.
///
/// A live stream cannot be continued from where it was paused: there is no position to return
/// to, and keeping everything since the pause is not practical. So a pause only stops the work
/// (the relay lets go of the station and sends nothing), and a resume starts again from nothing:
/// what was buffered is thrown away, the relay connects to the station again, and the buffer
/// fills from the live stream.
#[derive(Debug, Clone)]
pub struct RelayControl {
    paused: Arc<watch::Sender<bool>>,
    session: Arc<tokio::sync::Mutex<Option<Arc<Session>>>>,
    stats: Arc<Stats>,
    /// How much audio the buffer holds when it is ready: its start delay.
    target: Duration,
    /// The address of the relay, and how many times the stream was started.
    url: String,
    starts: Arc<AtomicU64>,
}

impl RelayControl {
    /// An address for starting the stream again. It is the relay's address with a new query
    /// (`?start=2`): the relay serves the same stream, but to the renderer it is a stream it has
    /// not loaded, so it does not take it for the one it already has (and ignore the request)
    /// when it is told to load it.
    pub fn fresh_url(&self) -> String {
        let number = self.starts.fetch_add(1, Ordering::SeqCst) + 1;
        format!("{}?start={number}", self.url)
    }

    /// Stops processing the stream, and throws away what was buffered: a live stream is not
    /// resumed from where it stopped, so the old audio is of no use, and the buffer shows empty.
    pub async fn pause(&self) {
        self.paused.send_replace(true);
        if let Some(session) = self.session.lock().await.as_ref() {
            session.fifo.clear();
        }
        self.stats.empty();
    }

    /// Starts again, from the live stream: the buffer is emptied, the connection that sent the
    /// old audio to the renderer is ended, and the relay connects to the station at once. The
    /// renderer has to start the stream again (it asks the relay for it anew); until the buffer
    /// holds its first seconds again, nothing is sent to it.
    pub async fn resume(&self) {
        if let Some(session) = self.session.lock().await.as_ref() {
            // the connection of the renderer that was paused ends, so that no old audio goes on
            session.takeover.send_modify(|generation| *generation += 1);
            session.fifo.clear();
            session.rebuffer.store(true, Ordering::SeqCst);
        }
        self.stats.resets.fetch_add(1, Ordering::SeqCst);
        self.stats.empty();
        self.cancel_handoff();
        self.paused.send_replace(false);
    }

    /// Prepares the change from one song to the next, for a renderer that shows what it was told
    /// about the track (it takes no song titles from inside the stream). Returns the address for
    /// the renderer to play next, which it is to be told along with `next` (the new song).
    ///
    /// The stream is ended cleanly where `next` starts, which is the end of the track for the
    /// renderer, and it goes on with the address given here, which the relay serves from that
    /// very place. The stream is cut only for a song that was prepared this way: if the renderer
    /// was not told (or refused), it goes on as it was, and only the title is old.
    pub fn prepare_handoff(&self, next: &TrackInfo) -> String {
        let number = self.stats.handoffs_prepared.fetch_add(1, Ordering::SeqCst) + 1;
        *lock(&self.stats.handoff) = Some((number, next.clone()));
        format!("{}?next={number}", self.url)
    }

    /// Gives up the change that was prepared: the stream is not cut.
    pub fn cancel_handoff(&self) {
        *lock(&self.stats.handoff) = None;
    }

    /// How many times the stream was cut for a change of song.
    pub fn handoffs_done(&self) -> u64 {
        *self.stats.handoffs_done.borrow()
    }

    /// Holds back the renderer: a request for the stream waits until [`open_gate`](Self::open_gate)
    /// is called. For a relay whose address the renderer is about to be given as the next stream.
    pub fn close_gate(&self) {
        self.stats.gate.send_replace(false);
    }

    /// Lets the renderer in again.
    pub fn open_gate(&self) {
        self.stats.gate.send_replace(true);
    }

    /// Ends the stream to the renderer at the next frame: the renderer plays what it has been
    /// sent and goes on with the address it was given as the next. The relay is given up: it
    /// tells the renderer no more songs.
    pub fn end_stream(&self) {
        self.stats.retired.store(true, Ordering::SeqCst);
        self.cancel_handoff();
        self.stats.end_requests.send_modify(|count| *count += 1);
    }

    /// Whether the relay was given up for another station.
    pub fn is_retired(&self) -> bool {
        self.stats.retired.load(Ordering::SeqCst)
    }

    /// Whether audio is being sent to the renderer now.
    pub fn is_sending(&self) -> bool {
        *self.stats.sending.borrow() > 0
    }

    /// Waits until no audio is sent to the renderer, and says whether that happened within
    /// `limit`.
    pub async fn wait_until_idle(&self, limit: Duration) -> bool {
        let mut sending = self.stats.sending.subscribe();
        tokio::time::timeout(limit, sending.wait_for(|count| *count == 0))
            .await
            .is_ok()
    }

    /// Waits until audio is being sent to the renderer, and says whether that happened within
    /// `limit`.
    pub async fn wait_until_sending(&self, limit: Duration) -> bool {
        let mut sending = self.stats.sending.subscribe();
        tokio::time::timeout(limit, sending.wait_for(|count| *count > 0))
            .await
            .is_ok()
    }

    /// Whether the processing is paused.
    pub fn is_paused(&self) -> bool {
        *self.paused.borrow()
    }

    /// The song that is being heard now, as far as the station says. A song is shown when the
    /// audio that starts it is due to be played, which is a few seconds after it arrived, so
    /// that what is shown is what is heard.
    pub fn track(&self) -> Option<TrackInfo> {
        let now = Instant::now();
        let mut due = lock(&self.stats.due_tracks);
        let mut heard = lock(&self.stats.heard_track);
        while due.front().is_some_and(|(at, _)| *at <= now) {
            *heard = due.pop_front().map(|(_, track)| track);
        }
        heard.clone()
    }

    /// The song the station announced last: the one at the live edge, which is heard when the
    /// buffer has played out. For telling the renderer what is about to play.
    pub fn latest_track(&self) -> Option<TrackInfo> {
        lock(&self.stats.latest_track).clone()
    }

    /// Waits until the station has said what the song is, or `timeout` has passed.
    pub async fn wait_for_track(&self, timeout: Duration) -> Option<TrackInfo> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(track) = self.latest_track() {
                return Some(track);
            }
            if Instant::now() >= deadline {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// How full the buffer is now. It can be read from the moment the relay exists: the buffer
    /// starts to fill then, and the status shows it filling.
    pub fn status(&self) -> BufferStatus {
        // paused: the audio is thrown away, and what was sent ahead to the renderer is of no use
        // either, because the renderer starts the stream again when it is resumed
        if *self.paused.borrow() {
            return BufferStatus {
                held: Duration::ZERO,
                ahead: Duration::ZERO,
                target: self.target,
            };
        }
        let held = self.stats.held.load(Ordering::Relaxed);
        let noted = self.stats.ahead.load(Ordering::Relaxed);
        let age = self
            .stats
            .now()
            .saturating_sub(self.stats.ahead_noted.load(Ordering::Relaxed));
        BufferStatus {
            held: Duration::from_millis(held),
            // what was sent ahead is played away as time goes by
            ahead: Duration::from_millis(noted.saturating_sub(age)),
            target: self.target,
        }
    }

    /// Waits until the buffer holds its first seconds again, and says whether it does. A station
    /// that is too slow ends the wait after three times the start delay and ten seconds.
    pub async fn wait_until_buffered(&self) -> bool {
        let limit = self.target * 3 + Duration::from_secs(10);
        self.wait_until_ready(limit).await.is_ok()
    }

    /// Waits until the buffer holds its first seconds, for at most `limit`. This is for a relay
    /// that no renderer has been given yet: the station is read and the buffer fills while
    /// whatever plays goes on. It fails at once when the station cannot be reached, and with a
    /// time-out when it is too slow.
    pub async fn wait_until_ready(&self, limit: Duration) -> Result<(), StreamError> {
        let deadline = Instant::now() + limit;
        loop {
            if Duration::from_millis(self.stats.held.load(Ordering::Relaxed)) >= self.target {
                return Ok(());
            }
            if let Some(error) = lock(&self.stats.station_error).take() {
                return Err(error);
            }
            if Instant::now() >= deadline {
                return Err(StreamError::Timeout);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

/// A running relay. The server stops when this is dropped.
#[derive(Debug)]
pub struct Relay {
    url: String,
    task: JoinHandle<()>,
    paused: Arc<watch::Sender<bool>>,
    buffered: bool,
    stats: Arc<Stats>,
    target: Duration,
    session: Arc<tokio::sync::Mutex<Option<Arc<Session>>>>,
    starts: Arc<AtomicU64>,
    /// Tasks that belong to this relay and stop with it.
    attached: Vec<StopOnDrop>,
}

/// What the tasks of a relay tell about the buffer, for [`Relay::buffer`].
#[derive(Debug)]
struct Stats {
    /// The audio held back, in milliseconds.
    held: AtomicU64,
    /// The audio sent ahead of the renderer when it was noted, in milliseconds.
    ahead: AtomicU64,
    /// When that was noted, in milliseconds since the relay started.
    ahead_noted: AtomicU64,
    /// The song the station announced last: the one at the live edge, not yet heard.
    latest_track: std::sync::Mutex<Option<TrackInfo>>,
    /// Songs that were sent to the renderer and are heard at the moment given.
    due_tracks: std::sync::Mutex<std::collections::VecDeque<(Instant, TrackInfo)>>,
    /// The song that is being heard now.
    heard_track: std::sync::Mutex<Option<TrackInfo>>,
    /// Connections accepted from the renderer.
    connections: AtomicU64,
    /// How many times the stream was started again (a resume): the task that reads the station
    /// lets go of its connection and connects again when this changes.
    resets: AtomicU64,
    /// The song that the renderer was told to play next, which the stream is cut for when its
    /// first audio comes: see [`RelayControl::prepare_handoff`].
    handoff: std::sync::Mutex<Option<(u64, TrackInfo)>>,
    /// Why the station could not be reached when the relay started: a relay that nobody has asked
    /// for audio yet tells it to whoever waits for the buffer to fill.
    station_error: std::sync::Mutex<Option<StreamError>>,
    /// How many hand-offs were prepared, and how many are done (the stream was cut for them).
    handoffs_prepared: AtomicU64,
    handoffs_done: watch::Sender<u64>,
    /// How many connections are sending audio to the renderer now.
    sending: watch::Sender<usize>,
    /// Whether the renderer is let in: while closed, a request for the stream waits (the renderer
    /// has been told this relay as the next stream, and must not get it before the stream that
    /// plays has ended).
    gate: watch::Sender<bool>,
    /// Counts the requests to end the stream now (see [`RelayControl::end_stream`]).
    end_requests: watch::Sender<u64>,
    /// Whether the relay has been given up for another station: it tells the renderer nothing
    /// more.
    retired: AtomicBool,
    /// When the audio that was sent before the last hand-off has been played: the next song is
    /// heard after that.
    handoff_play_at: std::sync::Mutex<Option<Instant>>,
    epoch: std::time::Instant,
}

impl Stats {
    fn new() -> Stats {
        Stats {
            held: AtomicU64::new(0),
            ahead: AtomicU64::new(0),
            ahead_noted: AtomicU64::new(0),
            latest_track: std::sync::Mutex::new(None),
            due_tracks: std::sync::Mutex::new(std::collections::VecDeque::new()),
            heard_track: std::sync::Mutex::new(None),
            connections: AtomicU64::new(0),
            resets: AtomicU64::new(0),
            handoff: std::sync::Mutex::new(None),
            station_error: std::sync::Mutex::new(None),
            handoffs_prepared: AtomicU64::new(0),
            handoffs_done: watch::channel(0).0,
            sending: watch::channel(0).0,
            gate: watch::channel(true).0,
            end_requests: watch::channel(0).0,
            retired: AtomicBool::new(false),
            handoff_play_at: std::sync::Mutex::new(None),
            epoch: std::time::Instant::now(),
        }
    }

    fn millis(duration: Duration) -> u64 {
        u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
    }

    fn now(&self) -> u64 {
        Stats::millis(self.epoch.elapsed())
    }
}

impl Relay {
    /// Starts serving `source` to the renderer at `renderer`, converted by `conversion` and
    /// labelled `content_type`. The server listens on the address of this machine that faces
    /// the renderer.
    pub async fn start(
        source: &str,
        conversion: Conversion,
        content_type: &str,
        renderer: IpAddr,
    ) -> Result<Relay, StreamError> {
        Relay::start_with(
            source,
            conversion,
            content_type,
            renderer,
            Some(BufferConfig::default()),
        )
        .await
    }

    /// Like [`start`](Self::start), with the buffering chosen. `None` passes the data on as it
    /// arrives. Only a conversion to plain FLAC is buffered: it is the one that knows how long
    /// the audio it holds plays.
    pub async fn start_with(
        source: &str,
        conversion: Conversion,
        content_type: &str,
        renderer: IpAddr,
        buffer: Option<BufferConfig>,
    ) -> Result<Relay, StreamError> {
        let client = StreamClient::new()?;
        let local = local_address_towards(renderer).await?;
        let listener = TcpListener::bind(SocketAddr::new(local, 0))
            .await
            .map_err(|e| StreamError::Io(e.kind().to_string()))?;
        let port = listener
            .local_addr()
            .map_err(|e| StreamError::Io(e.kind().to_string()))?
            .port();
        let extension = if content_type.contains("flac") {
            "flac"
        } else {
            "audio"
        };
        let path = format!("/{}.{extension}", random_token());
        let url = format!("http://{local}:{port}{path}");
        // kept alive here: a receiver whose sender is gone would report an end, not "not paused"
        let (paused_sender, paused_receiver) = watch::channel(false);
        let stats = Arc::new(Stats::new());
        let session = Arc::new(tokio::sync::Mutex::new(None));

        let job = Job {
            source: source.to_string(),
            conversion,
            content_type: content_type.to_string(),
            path,
            client,
            buffer: buffer.filter(|_| conversion == Conversion::OggFlacToFlac),
            paused: paused_receiver,
            stats: Arc::clone(&stats),
            session: Arc::clone(&session),
        };
        let buffered = job.buffer.is_some();
        // A buffered stream starts to fill now, not when the renderer first asks for it: the
        // renderer takes a moment to start, and the buffer is filling meanwhile. If the station
        // cannot be reached now, the renderer's first request tries again and reports it.
        if let Some(buffer) = job.buffer {
            let early = job.clone();
            tokio::spawn(async move {
                if let Err(error) = session_for(&early, buffer).await {
                    tracing::debug!(%error, "relay: the station could not be reached yet");
                    *lock(&early.stats.station_error) = Some(error);
                }
            });
        }
        let task = tokio::spawn(async move {
            // the connections end with this task: dropping the set aborts them
            let mut connections = JoinSet::new();
            loop {
                let Ok((socket, peer)) = listener.accept().await else {
                    return;
                };
                if peer.ip() != renderer {
                    tracing::debug!(%peer, "relay: refused a connection from another address");
                    continue;
                }
                let job = job.clone();
                let number = job.stats.connections.fetch_add(1, Ordering::Relaxed) + 1;
                tracing::debug!(number, %peer, "relay: the renderer connected");
                connections.spawn(async move {
                    let result = serve(socket, &job).await;
                    match result {
                        Ok(()) => tracing::debug!(number, "relay: the connection ended"),
                        Err(error) => {
                            tracing::debug!(number, %error, "relay: the connection ended")
                        }
                    }
                });
                while connections.try_join_next().is_some() {}
            }
        });
        Ok(Relay {
            url,
            task,
            paused: Arc::new(paused_sender),
            buffered,
            stats,
            target: buffer.map_or(Duration::ZERO, |b| b.prefill),
            session,
            starts: Arc::new(AtomicU64::new(0)),
            attached: Vec::new(),
        })
    }

    /// Lets a task live as long as this relay does: it is stopped when the relay is dropped.
    pub fn attach(&mut self, task: JoinHandle<()>) {
        self.attached.push(StopOnDrop(task));
    }

    /// The control to pause and resume the processing of the stream. `None` for a relay without a
    /// buffer, which has nothing to pause: it passes the data on as it arrives.
    pub fn control(&self) -> Option<RelayControl> {
        self.buffered.then(|| RelayControl {
            paused: Arc::clone(&self.paused),
            session: Arc::clone(&self.session),
            stats: Arc::clone(&self.stats),
            target: self.target,
            url: self.url.clone(),
            starts: Arc::clone(&self.starts),
        })
    }

    /// How much audio the relay holds back at the moment, for the renderer that was served last.
    /// Zero for a relay without a buffer.
    pub fn buffered(&self) -> Duration {
        Duration::from_millis(self.stats.held.load(Ordering::Relaxed))
    }

    /// How full the buffer is. `None` for a relay without a buffer.
    pub fn buffer(&self) -> Option<BufferStatus> {
        self.control().map(|control| control.status())
    }

    /// How many times the renderer has connected to the relay. A renderer that asks again after
    /// a pause shows up here.
    pub fn connections(&self) -> u64 {
        self.stats.connections.load(Ordering::Relaxed)
    }

    /// The address to give the renderer.
    pub fn url(&self) -> &str {
        &self.url
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// A lock that is taken even if a task panicked while it held it: the data is plain values.
fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Stats {
    /// Nothing is buffered and nothing was sent ahead, and the song that was heard is over.
    fn empty(&self) {
        lock(&self.due_tracks).clear();
        *lock(&self.heard_track) = None;
        *lock(&self.latest_track) = None;
        self.held.store(0, Ordering::Relaxed);
        self.ahead.store(0, Ordering::Relaxed);
        self.ahead_noted.store(self.now(), Ordering::Relaxed);
    }

    fn set_level(&self, fifo: &Fifo) {
        self.held
            .store(Stats::millis(fifo.buffered()), Ordering::Relaxed);
    }

    /// Notes how far ahead of playback the renderer has been sent audio.
    fn set_ahead(&self, ahead: Duration) {
        self.ahead.store(Stats::millis(ahead), Ordering::Relaxed);
        self.ahead_noted.store(self.now(), Ordering::Relaxed);
    }
}

/// The stream a relay buffers: one connection to the station and one FIFO, shared by every
/// connection the renderer makes. A renderer that connects again (after it was restarted, or
/// after a pause) is served from what is already buffered, at once, and the station is not
/// asked again.
#[derive(Debug)]
struct Session {
    fifo: Arc<Fifo>,
    /// The plain FLAC header, which every connection of the renderer starts with.
    header: watch::Receiver<Option<Vec<u8>>>,
    /// Held by the connection that is sending to the renderer. A connection that comes later
    /// takes over: it tells the earlier one (`takeover`) to stop and take back what it had not
    /// sent on, and waits for it, so that the audio stays in order.
    writer: tokio::sync::Mutex<()>,
    takeover: watch::Sender<u64>,
    /// Whether the next connection of the renderer starts from a full buffer: the first one, and
    /// the first one after a resume. A renderer that only reconnects to a stream that is playing
    /// (some do at every song change) is not made to wait for the cushion to build up again.
    rebuffer: AtomicBool,
    /// The task that reads the station; it ends with the session.
    _pump: StopOnDrop,
}

#[derive(Clone)]
struct Job {
    source: String,
    conversion: Conversion,
    content_type: String,
    path: String,
    client: StreamClient,
    buffer: Option<BufferConfig>,
    paused: watch::Receiver<bool>,
    stats: Arc<Stats>,
    /// The buffered stream that all connections of the renderer share.
    session: Arc<tokio::sync::Mutex<Option<Arc<Session>>>>,
}

/// The address of this machine that the renderer can reach (found by asking the operating
/// system which one it would use; nothing is sent).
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

fn random_token() -> String {
    let mut token = String::new();
    for _ in 0..2 {
        // each RandomState has its own random keys
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        token.push_str(&format!("{:016x}", hasher.finish()));
    }
    token
}

async fn serve(mut socket: TcpStream, job: &Job) -> Result<(), StreamError> {
    let io = |e: std::io::Error| StreamError::Io(e.kind().to_string());
    let request = tokio::time::timeout(REQUEST_TIMEOUT, read_request(&mut socket))
        .await
        .map_err(|_| StreamError::Timeout)??;
    let mut words = request.lines().next().unwrap_or("").split_whitespace();
    let (method, target) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    // a query (`?start=2`) only makes the address new to the renderer: it is not part of the path
    let path = target.split('?').next().unwrap_or("");
    if path != job.path {
        socket
            .write_all(b"HTTP/1.0 404 Not Found\r\nConnection: close\r\n\r\n")
            .await
            .map_err(io)?;
        return Ok(());
    }
    let headers = format!(
        "HTTP/1.0 200 OK\r\nContent-Type: {}\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
        job.content_type
    );
    // what the renderer asks for: whether it can take song titles inside the stream (the
    // `Icy-MetaData` header of radio streams), and what it is
    let asked = request.lines().skip(1).collect::<Vec<_>>().join(" | ");
    tracing::debug!(method, headers = %asked, "relay: a request from the renderer");
    match method {
        "HEAD" => socket.write_all(headers.as_bytes()).await.map_err(io),
        "GET" => {
            if let Some(buffer) = job.buffer {
                // a relay that was given to the renderer as the next stream lets it in when the
                // stream that plays has ended
                let mut gate = job.stats.gate.subscribe();
                if tokio::time::timeout(NEXT_SONG_WAIT, gate.wait_for(|open| *open))
                    .await
                    .is_err()
                {
                    tracing::debug!("relay: the gate stayed closed");
                    socket
                        .write_all(b"HTTP/1.0 503 Service Unavailable\r\nConnection: close\r\n\r\n")
                        .await
                        .map_err(io)?;
                    return Ok(());
                }
                // the renderer asks for the next song as soon as it was told to, which may be
                // well before the stream reaches it: it is answered when the stream does
                if let Some(number) = query_number(target, "next") {
                    let mut done = job.stats.handoffs_done.subscribe();
                    let wait = done.wait_for(|done| *done >= number);
                    // the connection that was to end at the song went away before it got there
                    // (the renderer closed it): nobody is left to cut the stream, and the
                    // renderer is not kept waiting for it
                    let abandoned = connection_abandoned(&job.stats);
                    let reached = tokio::time::timeout(NEXT_SONG_WAIT, async {
                        tokio::select! {
                            r = wait => r.is_ok(),
                            () = abandoned => false,
                        }
                    })
                    .await;
                    if reached == Ok(false) {
                        tracing::debug!(
                            number,
                            "relay: the connection of the song before is gone: serving the next song now"
                        );
                        let mut prepared = lock(&job.stats.handoff);
                        if prepared.as_ref().is_some_and(|(n, _)| *n <= number) {
                            // the stream must not be cut again for a song it has passed
                            *prepared = None;
                        }
                    } else if reached.is_err() {
                        // serving it would cut the song that plays: the renderer is told no
                        tracing::debug!(number, "relay: the next song did not come");
                        socket
                            .write_all(
                                b"HTTP/1.0 503 Service Unavailable\r\nConnection: close\r\n\r\n",
                            )
                            .await
                            .map_err(io)?;
                        return Ok(());
                    }
                }
                // a buffered stream: the first connection starts the session, later ones share it
                let (session, created) = match session_for(job, buffer).await {
                    Ok(found) => found,
                    Err(error) => {
                        let _ = socket
                            .write_all(b"HTTP/1.0 502 Bad Gateway\r\nConnection: close\r\n\r\n")
                            .await;
                        return Err(error);
                    }
                };
                socket.write_all(headers.as_bytes()).await.map_err(io)?;
                return serve_buffered(&mut socket, job, &session, created, buffer).await;
            }
            let mut upstream = match job.client.get(&job.source).await {
                Ok(upstream) => upstream,
                Err(error) => {
                    let _ = socket
                        .write_all(b"HTTP/1.0 502 Bad Gateway\r\nConnection: close\r\n\r\n")
                        .await;
                    return Err(error);
                }
            };
            socket.write_all(headers.as_bytes()).await.map_err(io)?;
            let mut converter = Converter::new(job.conversion);
            while let Some(chunk) = upstream.chunk().await? {
                let out = converter.convert(&chunk)?;
                if !out.is_empty() {
                    // an error here means the renderer went away
                    socket.write_all(&out).await.map_err(io)?;
                }
            }
            Ok(())
        }
        _ => socket
            .write_all(b"HTTP/1.0 405 Method Not Allowed\r\nConnection: close\r\n\r\n")
            .await
            .map_err(io),
    }
}

/// Lets audio go to the renderer at the speed it plays, with a lead.
///
/// A renderer takes data as fast as it is given. Without this, everything the relay holds would
/// be sent at once and the relay would never keep a cushion. The pacer tracks how much audio has
/// been sent and how far playback is believed to have got, and makes the writer wait until the
/// next piece is no more than `lead` ahead of that.
struct Pacer {
    lead: Duration,
    /// The moment at which playback is believed to have been at its start.
    started: Instant,
    /// How much audio has been sent.
    sent: Duration,
}

impl Pacer {
    fn new(lead: Duration) -> Pacer {
        Pacer {
            lead,
            started: Instant::now(),
            sent: Duration::ZERO,
        }
    }

    /// Waits until the next piece may be sent.
    async fn wait(&self) {
        tokio::time::sleep_until(self.started + self.sent.saturating_sub(self.lead)).await;
    }

    /// How long until a piece that is sent now is heard: what was sent before it plays first.
    /// (Called after the piece is written and before it is counted.)
    fn ahead_before_this_piece(&self) -> Duration {
        self.ahead()
    }

    /// How far ahead of playback the audio sent so far reaches.
    fn ahead(&self) -> Duration {
        let played = Instant::now().saturating_duration_since(self.started);
        self.sent.saturating_sub(played)
    }

    /// Notes that a piece that plays for `duration` was sent.
    fn sent(&mut self, duration: Duration) {
        self.sent += duration;
    }

    /// After a pause the renderer has still got what was sent ahead (the lead), and has played
    /// the rest: from here playback runs on from there.
    fn resumed(&mut self) {
        self.set_position(self.sent.saturating_sub(self.lead));
    }

    /// The relay had nothing to send. That alone does not mean the renderer ran dry: a station
    /// delivered in real time leaves the buffer empty at every piece while the renderer still
    /// holds the lead. Only when it has played all that was sent does playback stand at the end
    /// of it.
    fn starved(&mut self) {
        if self.ahead().is_zero() {
            self.set_position(self.sent);
        }
    }

    fn set_position(&mut self, played: Duration) {
        let now = Instant::now();
        self.started = now.checked_sub(played).unwrap_or(now);
    }
}

/// Stops a task when it goes out of scope.
#[derive(Debug)]
struct StopOnDrop(JoinHandle<()>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The session of the relay: the one that is running, or a new one when there is none or it
/// has ended (the station stayed away). The second value says whether it is new.
async fn session_for(job: &Job, buffer: BufferConfig) -> Result<(Arc<Session>, bool), StreamError> {
    let mut slot = job.session.lock().await;
    if let Some(session) = slot.as_ref()
        && !session.fifo.is_closed()
    {
        return Ok((Arc::clone(session), false));
    }
    // the first connection of the renderer: this is where an unreachable station shows up
    let first = job.client.get(&job.source).await?;
    let fifo = Fifo::new();
    let (header_sender, header) = watch::channel(None);
    let pump = StopOnDrop(tokio::spawn(pump(
        Upstream {
            client: job.client.clone(),
            source: job.source.clone(),
            paused: job.paused.clone(),
            stats: Arc::clone(&job.stats),
        },
        first,
        Arc::clone(&fifo),
        header_sender,
        buffer,
    )));
    let session = Arc::new(Session {
        fifo,
        header,
        writer: tokio::sync::Mutex::new(()),
        takeover: watch::channel(0).0,
        rebuffer: AtomicBool::new(true),
        _pump: pump,
    });
    *slot = Some(Arc::clone(&session));
    Ok((session, true))
}

/// How long a request for the next song waits for the stream to reach it.
const NEXT_SONG_WAIT: Duration = Duration::from_secs(40);

/// Resolves when the connection that was sending audio goes away, or at once when one was there
/// before (this is not the renderer's first) and none is sending now.
async fn connection_abandoned(stats: &Stats) {
    let mut sending = stats.sending.subscribe();
    if *sending.borrow() == 0 && stats.connections.load(Ordering::SeqCst) >= 2 {
        return;
    }
    // a connection is sending, or this is the first one: wait for the sender to end
    let mut seen = *sending.borrow() > 0;
    loop {
        if sending.changed().await.is_err() {
            return std::future::pending().await;
        }
        let now = *sending.borrow_and_update();
        if now > 0 {
            seen = true;
        } else if seen {
            return;
        }
    }
}

/// Counts a connection as sending audio for as long as it lives.
struct Sending<'a>(&'a Stats);

impl<'a> Sending<'a> {
    fn new(stats: &'a Stats) -> Sending<'a> {
        stats.sending.send_modify(|count| *count += 1);
        Sending(stats)
    }
}

impl Drop for Sending<'_> {
    fn drop(&mut self) {
        self.0.sending.send_modify(|count| *count -= 1);
    }
}

/// The number in the query of a request target, such as `3` for `?next=3`.
fn query_number(target: &str, name: &str) -> Option<u64> {
    target
        .split_once('?')?
        .1
        .split('&')
        .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('=')?.parse().ok())
}

/// How much audio a renderer that reconnects to a stream that plays waits for.
const RECONNECT_FILL: Duration = Duration::from_secs(1);

/// Sends the buffered stream to the renderer: its header, and then the audio from the FIFO at
/// the speed it plays, with a lead. Every connection waits until the buffer holds the first
/// seconds of audio: a live stream is not resumed from where it was, it is started again from
/// what is there.
async fn serve_buffered(
    socket: &mut TcpStream,
    job: &Job,
    session: &Session,
    created: bool,
    buffer: BufferConfig,
) -> Result<(), StreamError> {
    let io = |e: std::io::Error| StreamError::Io(e.kind().to_string());
    let fifo = &session.fifo;

    // an earlier connection of the renderer is told to stop and give back what it did not send
    // on; this one starts when it has
    let mut takeover = session.takeover.subscribe();
    session.takeover.send_modify(|generation| *generation += 1);
    takeover.borrow_and_update();
    let _writer = tokio::time::timeout(Duration::from_secs(2), session.writer.lock())
        .await
        .map_err(|_| tracing::debug!("relay: the earlier connection did not let go"))
        .ok();

    // the renderer waits for the first seconds, with a limit in case the station is too slow
    let limit = buffer.prefill * 3 + Duration::from_secs(10);
    let held = fifo.buffered();
    let full = session.rebuffer.swap(false, Ordering::SeqCst);
    let wanted = if full {
        buffer.prefill
    } else {
        // a reconnection to a stream that plays: a silence of the length of the prefill is what
        // makes a renderer give up
        buffer.prefill.min(RECONNECT_FILL)
    };
    let _ = tokio::time::timeout(limit, fifo.wait_for(wanted)).await;
    let mut header = session.header.clone();
    let header_bytes = tokio::time::timeout(limit, header.wait_for(|h| h.is_some()))
        .await
        .map_err(|_| StreamError::Timeout)?
        .map_err(|_| StreamError::Protocol("the stream has no header".into()))?
        .clone()
        .unwrap_or_default();
    tracing::debug!(
        buffered = ?fifo.buffered(),
        held_on_arrival = ?held,
        waited_for = ?wanted,
        full_rebuffer = full,
        new_session = created,
        "relay: sending the stream to the renderer"
    );
    socket.write_all(&header_bytes).await.map_err(io)?;

    // after a hand-off the renderer is still playing the end of the song before: what is sent now
    // is heard after it, and that end counts as audio ahead
    let mut pacer = Pacer::new(buffer.lead);
    if let Some(play_at) = *lock(&job.stats.handoff_play_at) {
        pacer.sent(play_at.saturating_duration_since(Instant::now()));
    }
    send_audio(socket, job, session, &mut takeover, pacer).await
}

/// The loop of [`serve_buffered`]: until the renderer goes away, the stream ends, or another
/// connection of the renderer takes over.
async fn send_audio(
    socket: &mut TcpStream,
    job: &Job,
    session: &Session,
    takeover: &mut watch::Receiver<u64>,
    mut pacer: Pacer,
) -> Result<(), StreamError> {
    let io = |e: std::io::Error| StreamError::Io(e.kind().to_string());
    let fifo = &session.fifo;
    let _sending = Sending::new(&job.stats);
    let mut sink = [0u8; 64];
    let mut end = job.stats.end_requests.subscribe();
    end.borrow_and_update();
    let mut paused = job.paused.clone();
    let mut reported = Instant::now();
    let mut sent_bytes = 0usize;
    let mut sent_any = false;
    let mut empty_said: Option<Instant> = None;
    loop {
        // while paused nothing is sent: what is buffered stays buffered for the resume
        if *paused.borrow() {
            tokio::select! {
                _ = takeover.changed() => return Ok(()),
                resumed = paused.wait_for(|paused| !*paused) => {
                    if resumed.is_err() {
                        return Ok(());
                    }
                }
            }
            pacer.resumed();
            tracing::debug!(held = ?fifo.buffered(), "relay: sending again after the pause");
        }
        let starving = fifo.is_empty();
        let chunk = tokio::select! {
            biased;
            _ = takeover.changed() => return Ok(()),
            // the stream is to end here, between two frames: the renderer goes on with the next
            _ = end.changed() => {
                tracing::debug!("relay: ending the stream for the next station");
                return Ok(());
            }
            // a renderer that closes the connection while there is nothing to send is noticed
            // at once, not at the next write
            gone = socket.read(&mut sink) => {
                if matches!(gone, Ok(0) | Err(_)) {
                    tracing::debug!("relay: the renderer closed the connection");
                    return Ok(());
                }
                continue;
            }
            chunk = fifo.pop() => match chunk {
                Some(chunk) => chunk,
                None => return Ok(()),
            },
        };
        if starving {
            // a station that is delivered in real time empties the buffer at every frame: say it
            // now and then, not hundreds of times a second
            if empty_said.is_none_or(|at| at.elapsed() >= Duration::from_secs(10)) {
                tracing::debug!("relay: the buffer ran empty: the renderer is waiting for audio");
                empty_said = Some(Instant::now());
            }
            pacer.starved();
        }
        // the first audio of a song that the renderer was told to play next: the stream ends
        // here, and the renderer goes on with the address it was given for it
        if let Some(track) = &chunk.track {
            let prepared = {
                let mut prepared = lock(&job.stats.handoff);
                if prepared
                    .as_ref()
                    .is_some_and(|(_, next)| next == track.as_ref())
                {
                    prepared.take()
                } else {
                    None
                }
            };
            if let Some((number, _)) = prepared
                && sent_any
            {
                tracing::debug!(number, song = ?track.headline(), "relay: ending the stream for the next song");
                *lock(&job.stats.handoff_play_at) = Some(Instant::now() + pacer.ahead());
                fifo.push_front(chunk);
                job.stats.handoffs_done.send_replace(number);
                return Ok(());
            }
        }
        job.stats.set_level(fifo);
        pacer.wait().await;
        // an error here means the renderer went away
        let started = Instant::now();
        // a renderer that has stopped reading (paused) would keep this write for ever; another
        // connection taking over ends it
        let written = tokio::select! {
            biased;
            _ = takeover.changed() => return Ok(()),
            written = socket.write_all(&chunk.bytes) => written.map_err(io),
        };
        let took = started.elapsed();
        if took > Duration::from_millis(150) {
            // the renderer does not take data: it is busy, or its own buffer is full, or paused
            tracing::debug!(
                ?took,
                bytes = chunk.bytes.len(),
                "relay: the renderer was slow to take data"
            );
        }
        written?;
        if let Some(track) = &chunk.track {
            // the audio that was sent before this piece plays first: the song is heard after it
            let mut due = Instant::now() + pacer.ahead_before_this_piece();
            // after a hand-off the renderer is still playing the end of the song before
            if let Some(play_at) = lock(&job.stats.handoff_play_at).take() {
                due = due.max(play_at);
            }
            lock(&job.stats.due_tracks).push_back((due, track.as_ref().clone()));
        }
        sent_bytes += chunk.bytes.len();
        sent_any = true;
        pacer.sent(chunk.duration);
        job.stats.set_ahead(pacer.ahead());
        if reported.elapsed() >= Duration::from_secs(2) {
            tracing::debug!(
                held = ?fifo.buffered(),
                ahead = ?pacer.ahead(),
                sent_kb = sent_bytes / 1000,
                "relay: the state of the buffer"
            );
            reported = Instant::now();
            sent_bytes = 0;
        }
    }
}

/// What the task that reads the station needs to know. It is not the whole `Job`: the session
/// holds this task, and the job holds the session.
struct Upstream {
    client: StreamClient,
    source: String,
    paused: watch::Receiver<bool>,
    stats: Arc<Stats>,
}

/// Reads the station into the FIFO, converting on the way. When the station ends or fails, it
/// connects again, waiting a little longer each time, until it has been silent for
/// `buffer.give_up`: the renderer meanwhile plays what is buffered. While the relay is paused it
/// reads nothing and has no connection to the station. The plain FLAC header is not put into the
/// FIFO but handed to the session, because every connection of the renderer starts with it.
async fn pump(
    upstream_info: Upstream,
    first: super::client::StreamResponse,
    fifo: Arc<Fifo>,
    header_sender: watch::Sender<Option<Vec<u8>>>,
    buffer: BufferConfig,
) {
    let Upstream {
        client,
        source,
        mut paused,
        stats,
    } = upstream_info;
    let mut upstream = Some(first);
    let mut rewrapper = FlacRewrapper::new();
    let mut last_data = Instant::now();
    // how long to wait before connecting again; zero right after a resume
    let mut wait = Duration::from_secs(1);
    let mut resets_seen = stats.resets.load(Ordering::SeqCst);
    loop {
        // the stream was started again: whatever was read before is old. The connection is
        // dropped, what was buffered is thrown away, and the station is asked again at once
        let resets = stats.resets.load(Ordering::SeqCst);
        if resets != resets_seen {
            resets_seen = resets;
            upstream = None;
            fifo.clear();
            stats.empty();
            rewrapper.restart();
            last_data = Instant::now();
            wait = Duration::ZERO;
            tracing::debug!("relay: started again from the live stream");
        }
        // no connection: make one (after a pause at once, after a failure with growing waits)
        let Some(mut connection) = upstream.take() else {
            if last_data.elapsed() >= buffer.give_up {
                tracing::debug!("relay: the station stayed away, ending the stream");
                fifo.close();
                return;
            }
            tokio::time::sleep(wait).await;
            match client.get(&source).await {
                Ok(next) => {
                    tracing::debug!("relay: connected to the station");
                    upstream = Some(next);
                    rewrapper.restart();
                }
                Err(error) => {
                    tracing::debug!(%error, "relay: connecting failed");
                    wait = (wait * 2).clamp(Duration::from_secs(1), Duration::from_secs(8));
                }
            }
            continue;
        };

        // one piece of the stream, unless the relay is paused meanwhile
        let next = tokio::select! {
            biased;
            _ = paused.wait_for(|paused| *paused) => None,
            next = connection.chunk() => Some(next),
        };
        let chunk = match next {
            None => {
                // paused: close the connection, do nothing until resumed, then connect at once.
                // A piece that was on its way into the buffer when the pause came is old too
                drop(connection);
                fifo.clear();
                stats.empty();
                tracing::debug!("relay: paused, the buffer is empty");
                if paused.wait_for(|paused| !*paused).await.is_err() {
                    return;
                }
                tracing::debug!("relay: resumed");
                last_data = Instant::now();
                wait = Duration::ZERO;
                continue;
            }
            Some(Ok(Some(chunk))) => {
                upstream = Some(connection);
                chunk
            }
            Some(Ok(None)) => {
                tracing::debug!("relay: the station ended the stream");
                wait = Duration::from_secs(1);
                continue;
            }
            Some(Err(error)) => {
                tracing::debug!(%error, "relay: reading the station failed");
                wait = Duration::from_secs(1);
                continue;
            }
        };

        last_data = Instant::now();
        wait = Duration::from_secs(1);
        let segments = match rewrapper.push_frames(&chunk) {
            Ok(segments) => segments,
            Err(error) => {
                tracing::debug!(%error, "relay: the stream cannot be converted");
                fifo.close();
                return;
            }
        };
        let rate = rewrapper.info().map_or(0, |i| i.sample_rate);
        for segment in segments {
            if segment.bytes.starts_with(b"fLaC") {
                // the header: kept by the session, and only the first one is needed
                header_sender.send_if_modified(|header| {
                    let new = header.is_none();
                    if new {
                        *header = Some(segment.bytes.clone());
                    }
                    new
                });
                continue;
            }
            let duration = if rate == 0 {
                Duration::ZERO
            } else {
                Duration::from_secs_f64(f64::from(segment.samples) / f64::from(rate))
            };
            let track = segment.track.map(Arc::new);
            if let Some(track) = &track {
                tracing::debug!(song = ?track.headline(), "relay: the station announced a song");
                *lock(&stats.latest_track) = Some(track.as_ref().clone());
            }
            let chunk = Chunk {
                bytes: segment.bytes,
                duration,
                track,
            };
            if !fifo.push(chunk, buffer.capacity).await {
                return;
            }
            stats.set_level(&fifo);
        }
    }
}

async fn read_request(socket: &mut TcpStream) -> Result<String, StreamError> {
    let mut data = Vec::new();
    let mut buffer = [0u8; 1024];
    while !data.windows(4).any(|w| w == b"\r\n\r\n") {
        if data.len() > MAX_REQUEST {
            return Err(StreamError::Protocol("request too large".into()));
        }
        let n = socket
            .read(&mut buffer)
            .await
            .map_err(|e| StreamError::Io(e.kind().to_string()))?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buffer[..n]);
    }
    Ok(String::from_utf8_lossy(&data).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    fn status(held: u64, ahead: u64, target: u64) -> BufferStatus {
        BufferStatus {
            held: Duration::from_millis(held),
            ahead: Duration::from_millis(ahead),
            target: Duration::from_millis(target),
        }
    }

    #[test]
    fn the_percentage_is_a_multiple_of_ten_at_every_level_and_never_goes_down_as_it_fills() {
        let mut last = 0;
        for held in 0..=6000 {
            let percent = status(held, 0, 5000).percent();
            assert_eq!(percent % 10, 0, "{held} ms reads {percent}");
            assert!(percent <= 100);
            assert!(percent >= last, "{held} ms reads {percent}, after {last}");
            last = percent;
        }
        assert_eq!(last, 100);
    }

    #[test]
    fn the_buffer_is_a_percentage_of_what_is_wanted() {
        // the cushion is what the relay holds plus what the renderer was sent ahead
        assert_eq!(status(3000, 2000, 5000).percent(), 100);
        assert_eq!(status(1500, 1000, 5000).percent(), 50);
        assert_eq!(status(0, 0, 5000).percent(), 0);
        assert_eq!(status(1000, 0, 5000).percent(), 20);
        // always a multiple of 10, rounded up: 81 to 90 read 90, 91 and more read 100
        for held in 81..=90 {
            assert_eq!(status(held, 0, 100).percent(), 90, "{held}%");
        }
        for held in 91..=100 {
            assert_eq!(status(held, 0, 100).percent(), 100, "{held}%");
        }
        assert_eq!(status(76, 0, 100).percent(), 80);
        assert_eq!(status(2850, 0, 5000).percent(), 60, "57% reads 60");
        assert_eq!(status(2900, 0, 5000).percent(), 60, "58% reads 60");
        assert_eq!(status(4500, 0, 5000).percent(), 90, "exactly 90% stays 90");
        assert_eq!(status(4510, 0, 5000).percent(), 100);
        assert_eq!(status(4750, 0, 5000).percent(), 100, "95% reads 100");
        // anything at all reads at least 10, and only nothing reads 0
        assert_eq!(status(10, 0, 5000).percent(), 10);
        assert_eq!(status(0, 1, 5000).percent(), 10);
        assert_eq!(status(500, 0, 5000).percent(), 10, "exactly 10% stays 10");
        assert_eq!(status(510, 0, 5000).percent(), 20);
        // more than wanted is full, not more
        assert_eq!(status(20_000, 2000, 5000).percent(), 100);
        // nothing wanted: nothing to be short of
        assert_eq!(status(0, 0, 0).percent(), 100);
        assert_eq!(
            status(1500, 1000, 5000).total(),
            Duration::from_millis(2500)
        );
    }

    /// The seconds, from the start, at which each of `count` pieces of one second may be sent.
    async fn send_times(pacer: &mut Pacer, count: usize, start: Instant) -> Vec<u64> {
        let mut times = Vec::new();
        for _ in 0..count {
            pacer.wait().await;
            times.push(start.elapsed().as_secs());
            pacer.sent(SECOND);
        }
        times
    }

    #[tokio::test(start_paused = true)]
    async fn the_lead_goes_at_once_and_then_audio_goes_at_the_speed_it_plays() {
        let start = Instant::now();
        let mut pacer = Pacer::new(2 * SECOND);
        // seconds 0, 1 and 2 are the lead; after that one second of audio per second
        assert_eq!(send_times(&mut pacer, 6, start).await, [0, 0, 0, 1, 2, 3]);
    }

    #[tokio::test(start_paused = true)]
    async fn after_a_pause_the_audio_goes_on_at_the_speed_it_plays() {
        let start = Instant::now();
        let mut pacer = Pacer::new(2 * SECOND);
        send_times(&mut pacer, 6, start).await; // 6 seconds sent, at 3 seconds in
        // paused for a minute: playback did not move
        tokio::time::advance(60 * SECOND).await;
        pacer.resumed();
        let resumed = Instant::now();
        // the renderer still has the 2 seconds of lead: no burst, the pace goes on at once
        assert_eq!(send_times(&mut pacer, 3, resumed).await, [0, 1, 2]);
    }

    #[tokio::test(start_paused = true)]
    async fn without_the_pause_being_noticed_the_time_would_be_taken_for_playing() {
        // the reason for `resumed`: the clock ran on during the pause
        let start = Instant::now();
        let mut pacer = Pacer::new(2 * SECOND);
        send_times(&mut pacer, 6, start).await;
        tokio::time::advance(60 * SECOND).await;
        // without resumed(): everything is "late", so a flood of audio would be sent at once
        let flood = Instant::now();
        assert_eq!(send_times(&mut pacer, 3, flood).await, [0, 0, 0]);
    }

    #[tokio::test(start_paused = true)]
    async fn after_running_out_of_audio_a_new_lead_is_sent_and_then_the_pace_goes_on() {
        let start = Instant::now();
        let mut pacer = Pacer::new(2 * SECOND);
        send_times(&mut pacer, 6, start).await;
        // nothing to send for 10 seconds: the renderer played all of it and waited
        tokio::time::advance(10 * SECOND).await;
        pacer.starved();
        let again = Instant::now();
        assert_eq!(send_times(&mut pacer, 5, again).await, [0, 0, 0, 1, 2]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_header_without_audio_never_waits() {
        let mut pacer = Pacer::new(SECOND);
        let start = Instant::now();
        for _ in 0..5 {
            pacer.wait().await;
            pacer.sent(Duration::ZERO);
        }
        assert_eq!(start.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn an_empty_buffer_does_not_take_away_a_lead_the_renderer_still_holds() {
        let start = Instant::now();
        let mut pacer = Pacer::new(2 * SECOND);
        send_times(&mut pacer, 3, start).await; // 3 seconds sent, none played yet
        tokio::time::advance(SECOND).await;
        pacer.starved();
        assert_eq!(pacer.ahead(), 2 * SECOND);
    }

    #[tokio::test(start_paused = true)]
    async fn audio_that_is_still_playing_after_a_hand_off_counts_as_ahead() {
        let mut pacer = Pacer::new(5 * SECOND);
        pacer.sent(3 * SECOND);
        assert_eq!(pacer.ahead(), 3 * SECOND);
    }
}
