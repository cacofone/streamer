//! The relay against a fake station: a renderer asks the relay, the relay asks the station and
//! passes the stream on converted, buffered, and reconnecting when the station drops.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use streamer_core::stream::{BufferConfig, Conversion, FlacRewrapper, Relay};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const OGG_440: &[u8] = include_bytes!("fixtures/flac/tone440.oga");
const OGG_880: &[u8] = include_bytes!("fixtures/flac/tone880.oga");
const CHAINED: &[u8] = include_bytes!("fixtures/flac/chained.oga");
const FLAC_440: &[u8] = include_bytes!("fixtures/flac/tone440.flac");
const FLAC_880: &[u8] = include_bytes!("fixtures/flac/tone880.flac");
/// Two songs of 0.4 seconds, each with what the station says about it (artist, title and so on).
const SONGS: &[u8] = include_bytes!("fixtures/flac/songs.oga");
/// Three seconds of audio in frames of 72 ms.
const TONE_3S: &[u8] = include_bytes!("fixtures/flac/tone8k_3s.oga");
const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

/// Each fixture is 0.4 seconds of audio.
fn buffer(prefill_ms: u64) -> BufferConfig {
    BufferConfig {
        prefill: Duration::from_millis(prefill_ms),
        // the fixtures are short: send them as soon as they are there
        lead: Duration::from_secs(2),
        capacity: Duration::from_secs(2),
        give_up: Duration::from_millis(1500),
    }
}

fn frames(flac: &[u8]) -> &[u8] {
    let mut at = 4;
    loop {
        let last = flac[at] & 0x80 != 0;
        let len = (usize::from(flac[at + 1]) << 16)
            | (usize::from(flac[at + 2]) << 8)
            | usize::from(flac[at + 3]);
        at += 4 + len;
        if last {
            return &flac[at..];
        }
    }
}

/// What the station does after it has served all its parts.
#[derive(Clone, Copy)]
enum After {
    /// Keep the connection open and silent, as a live station that has gone quiet.
    Hold,
    /// Stop listening: further connections are refused.
    Refuse,
}

/// A station whose n-th connection is served `parts[n]` (then the connection is closed). After
/// the last part it does what `after` says.
async fn station_with_parts(parts: Vec<&'static [u8]>, after: After) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let count = Arc::new(AtomicUsize::new(0));
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let n = count.fetch_add(1, Ordering::SeqCst);
            let part = parts.get(n).copied();
            if part.is_none() && matches!(after, After::Refuse) {
                return; // the listener is dropped: no more connections
            }
            tokio::spawn(async move {
                let mut buffer = [0u8; 2048];
                let _ = socket.read(&mut buffer).await;
                let _ = socket
                    .write_all(b"HTTP/1.0 200 OK\r\nContent-Type: audio/flac\r\n\r\n")
                    .await;
                match part {
                    // in small pieces, as a live stream arrives
                    Some(body) => {
                        for piece in body.chunks(777) {
                            if socket.write_all(piece).await.is_err() {
                                return;
                            }
                        }
                    }
                    None => tokio::time::sleep(Duration::from_secs(60)).await,
                }
            });
        }
    });
    format!("http://127.0.0.1:{port}/live")
}

/// A station that serves one body to every connection, then closes it.
async fn station(content_type: &'static str, body: &'static [u8]) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut buffer = [0u8; 2048];
                let _ = socket.read(&mut buffer).await;
                let head = format!("HTTP/1.0 200 OK\r\nContent-Type: {content_type}\r\n\r\n");
                let _ = socket.write_all(head.as_bytes()).await;
                for piece in body.chunks(777) {
                    if socket.write_all(piece).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    format!("http://127.0.0.1:{port}/live")
}

async fn connect(relay_url: &str, method: &str, path_override: Option<&str>) -> TcpStream {
    let url = url::Url::parse(relay_url).unwrap();
    let mut socket = TcpStream::connect((url.host_str().unwrap(), url.port().unwrap()))
        .await
        .unwrap();
    let with_query = match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_string(),
    };
    let path = path_override.unwrap_or(&with_query);
    socket
        .write_all(format!("{method} {path} HTTP/1.0\r\nHost: x\r\n\r\n").as_bytes())
        .await
        .unwrap();
    socket
}

/// Sends a request to the relay and returns everything it answers until it closes.
async fn ask(relay_url: &str, method: &str, path_override: Option<&str>) -> Vec<u8> {
    let mut socket = connect(relay_url, method, path_override).await;
    let mut out = Vec::new();
    socket.read_to_end(&mut out).await.unwrap();
    out
}

/// Reads the answer's headers, then exactly `length` bytes of body. Also says how long the first
/// byte of the body took.
async fn ask_body(relay_url: &str, length: usize) -> (String, Vec<u8>, Duration) {
    let started = Instant::now();
    let mut socket = connect(relay_url, "GET", None).await;
    let mut data = Vec::new();
    let mut first_body_byte = None;
    let mut buffer = [0u8; 4096];
    let result = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let n = socket.read(&mut buffer).await.unwrap();
            if n == 0 {
                break;
            }
            data.extend_from_slice(&buffer[..n]);
            if let Some(at) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                if data.len() > at + 4 && first_body_byte.is_none() {
                    first_body_byte = Some(started.elapsed());
                }
                if data.len() >= at + 4 + length {
                    break;
                }
            }
        }
    })
    .await;
    assert!(
        result.is_ok(),
        "the stream stalled after {} bytes",
        data.len()
    );
    let (head, body) = split(&data);
    (
        head,
        body[..length.min(body.len())].to_vec(),
        first_body_byte.unwrap_or_default(),
    )
}

fn split(answer: &[u8]) -> (String, &[u8]) {
    let at = answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    (
        String::from_utf8_lossy(&answer[..at]).into_owned(),
        &answer[at + 4..],
    )
}

#[tokio::test]
async fn an_ogg_flac_station_is_served_as_plain_flac() {
    let source = station("audio/flac", CHAINED).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(buffer(300)),
    )
    .await
    .unwrap();
    assert!(relay.url().starts_with("http://127.0.0.1:"));
    assert!(relay.url().ends_with(".flac"));

    let frames_440_880 = [frames(FLAC_440), frames(FLAC_880)].concat();
    let (head, body, _) = ask_body(relay.url(), 42 + frames_440_880.len()).await;
    assert!(head.starts_with("HTTP/1.0 200 OK"), "{head}");
    assert!(head.contains("Content-Type: audio/flac"));
    assert_eq!(&body[..4], b"fLaC");
    assert_eq!(&body[4..8], &[0x80, 0, 0, 34]);
    // the first song is the same bytes; the frames of the second are numbered on from the first
    // (see flac_rewrap.rs), so that what is inside them is what is compared
    let first = frames(FLAC_440).len();
    assert_eq!(&body[42..42 + first], frames(FLAC_440));
    assert_eq!(body.len(), 42 + frames_440_880.len());
    let end = body.len() - 2;
    assert_eq!(
        &body[end - 28..end],
        &frames_440_880[end - 28 - 42..end - 42]
    );
}

#[tokio::test]
async fn a_station_that_drops_is_reconnected_and_the_header_is_not_repeated() {
    // the first connection ends after 0.4 seconds; the second brings the next 0.4
    let source = station_with_parts(vec![OGG_440, OGG_880], After::Hold).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(buffer(300)),
    )
    .await
    .unwrap();
    let expected = [frames(FLAC_440), frames(FLAC_880)].concat();
    let (_, body, _) = ask_body(relay.url(), 42 + expected.len()).await;
    // all audio, in order, with nothing lost or repeated: the first song is the same bytes, the
    // second has its frames numbered on from the first, and the same audio inside
    let first = frames(FLAC_440).len();
    assert_eq!(&body[42..42 + first], frames(FLAC_440));
    assert_eq!(body.len(), 42 + expected.len());
    let end = body.len() - 2;
    assert_eq!(&body[end - 28..end], &expected[end - 28 - 42..end - 42]);
    assert_eq!(
        body.windows(4).filter(|w| w == b"fLaC").count(),
        1,
        "one header"
    );
}

#[tokio::test]
async fn nothing_is_sent_before_the_first_seconds_have_arrived() {
    // 0.6 seconds are asked for, but one connection only has 0.4: the second comes after the
    // reconnect, about a second later
    let source = station_with_parts(vec![OGG_440, OGG_880], After::Hold).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(buffer(600)),
    )
    .await
    .unwrap();
    let (_, body, first_byte) = ask_body(relay.url(), 100).await;
    assert_eq!(&body[..4], b"fLaC");
    assert!(
        first_byte >= Duration::from_millis(900),
        "the stream started after {first_byte:?}, before 0.6 seconds of audio were there"
    );
}

#[tokio::test]
async fn a_station_that_stays_away_ends_the_stream_after_a_while() {
    let source = station_with_parts(vec![OGG_440], After::Refuse).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(buffer(300)),
    )
    .await
    .unwrap();
    let started = Instant::now();
    let answer = tokio::time::timeout(Duration::from_secs(15), ask(relay.url(), "GET", None))
        .await
        .expect("the stream must end");
    let (_, body) = split(&answer);
    // what was buffered is delivered first, then the stream ends
    assert_eq!(&body[42..], frames(FLAC_440));
    assert!(
        started.elapsed() >= Duration::from_secs(1),
        "it tried again before giving up"
    );
}

#[tokio::test]
async fn a_head_request_gets_the_headers_only() {
    let source = station("audio/flac", CHAINED).await;
    let relay = Relay::start(&source, Conversion::OggFlacToFlac, "audio/flac", LOOPBACK)
        .await
        .unwrap();
    let answer = ask(relay.url(), "HEAD", None).await;
    let (head, body) = split(&answer);
    assert!(head.starts_with("HTTP/1.0 200 OK"));
    assert!(body.is_empty());
}

#[tokio::test]
async fn any_other_path_is_not_found_so_the_relay_is_no_proxy() {
    let source = station("audio/flac", CHAINED).await;
    let relay = Relay::start(&source, Conversion::OggFlacToFlac, "audio/flac", LOOPBACK)
        .await
        .unwrap();
    for path in [
        "/",
        "/stream.flac",
        "/../etc/passwd",
        "/http://example.org/",
    ] {
        let answer = ask(relay.url(), "GET", Some(path)).await;
        assert!(
            String::from_utf8_lossy(&answer).starts_with("HTTP/1.0 404"),
            "{path}"
        );
    }
}

#[tokio::test]
async fn passthrough_gives_the_bytes_unchanged_and_unbuffered() {
    let source = station("audio/mpeg", b"0123456789abcdef").await;
    let relay = Relay::start(&source, Conversion::Passthrough, "audio/mpeg", LOOPBACK)
        .await
        .unwrap();
    let started = Instant::now();
    let answer = ask(relay.url(), "GET", None).await;
    assert_eq!(split(&answer).1, b"0123456789abcdef");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "no waiting for a buffer to fill"
    );
}

#[tokio::test]
async fn a_station_that_is_down_gives_a_bad_gateway() {
    // nothing listens on this port
    let relay = Relay::start(
        "http://127.0.0.1:1/live",
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
    )
    .await
    .unwrap();
    let answer = ask(relay.url(), "GET", None).await;
    assert!(String::from_utf8_lossy(&answer).starts_with("HTTP/1.0 502"));
}

#[tokio::test]
async fn the_server_stops_when_the_relay_is_dropped() {
    let source = station("audio/mpeg", b"x").await;
    let relay = Relay::start(&source, Conversion::Passthrough, "audio/mpeg", LOOPBACK)
        .await
        .unwrap();
    let url = url::Url::parse(relay.url()).unwrap();
    let address = (url.host_str().unwrap().to_string(), url.port().unwrap());
    drop(relay);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(TcpStream::connect(address).await.is_err());
}

/// What a station saw of the relay.
#[derive(Default)]
struct Seen {
    connections: AtomicUsize,
    /// Connections that the relay closed.
    closed_by_relay: AtomicUsize,
}

/// A station that stays connected: the n-th connection gets `parts[n]` and is then kept open,
/// like a live station, until the other side closes it.
async fn live_station(parts: Vec<&'static [u8]>) -> (String, Arc<Seen>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Seen::default());
    let shared = Arc::clone(&seen);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let n = shared.connections.fetch_add(1, Ordering::SeqCst);
            let part = parts.get(n).copied().unwrap_or(&[]);
            let seen = Arc::clone(&shared);
            tokio::spawn(async move {
                let mut buffer = [0u8; 2048];
                let _ = socket.read(&mut buffer).await;
                let _ = socket
                    .write_all(b"HTTP/1.0 200 OK\r\nContent-Type: audio/flac\r\n\r\n")
                    .await;
                for piece in part.chunks(777) {
                    if socket.write_all(piece).await.is_err() {
                        return;
                    }
                }
                // keep the connection open until the relay closes it
                loop {
                    match socket.read(&mut buffer).await {
                        Ok(0) | Err(_) => {
                            seen.closed_by_relay.fetch_add(1, Ordering::SeqCst);
                            return;
                        }
                        Ok(_) => {}
                    }
                }
            });
        }
    });
    (format!("http://127.0.0.1:{port}/live"), seen)
}

/// Reads from the relay until `data` holds a full header and `body_length` bytes of body.
async fn read_until_body(socket: &mut TcpStream, data: &mut Vec<u8>, body_length: usize) {
    let mut buffer = [0u8; 4096];
    let done = |data: &Vec<u8>| {
        data.windows(4)
            .position(|w| w == b"\r\n\r\n")
            .is_some_and(|at| data.len() >= at + 4 + body_length)
    };
    let result = tokio::time::timeout(Duration::from_secs(10), async {
        while !done(data) {
            let n = socket.read(&mut buffer).await.unwrap();
            assert!(n > 0, "the relay ended the stream");
            data.extend_from_slice(&buffer[..n]);
        }
    })
    .await;
    assert!(result.is_ok(), "stalled with {} bytes", data.len());
}

async fn wait_until(what: &str, condition: impl Fn() -> bool) {
    let started = Instant::now();
    while !condition() {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn pausing_stops_the_processing_and_a_resume_starts_the_stream_again_from_the_station() {
    let (source, seen) = live_station(vec![OGG_440, OGG_880]).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(buffer(300)),
    )
    .await
    .unwrap();
    let control = relay.control().expect("a buffered relay can be paused");
    assert!(!control.is_paused());

    // the renderer connects and gets the header and the first 0.4 seconds
    let first = frames(FLAC_440).len();
    let second = frames(FLAC_880).len();
    let mut socket = connect(relay.url(), "GET", None).await;
    let mut data = Vec::new();
    read_until_body(&mut socket, &mut data, 42 + first).await;
    assert_eq!(seen.connections.load(Ordering::SeqCst), 1);

    // paused: the relay lets go of the station, and does not connect again
    control.pause().await;
    assert!(control.is_paused());
    wait_until("the connection to the station to be closed", || {
        seen.closed_by_relay.load(Ordering::SeqCst) == 1
    })
    .await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(
        seen.connections.load(Ordering::SeqCst),
        1,
        "nothing is processed while paused, not even a reconnect"
    );

    // resumed: the stream starts again. The old connection of the renderer ends (it has to ask
    // for the stream anew), and the relay connects to the station at once
    control.resume().await;
    assert!(!control.is_paused());
    wait_until("the second connection to the station", || {
        seen.connections.load(Ordering::SeqCst) == 2
    })
    .await;
    let mut rest = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(2), socket.read_to_end(&mut rest)).await;

    // the renderer asks again: it gets a header, and then the new audio from the station, which
    // is the next part: nothing of what was buffered before the pause comes again
    let client = Taker::connect(relay.url()).await;
    let all = frames(FLAC_880);
    // the end of the second part, without its frame checksum: the frames of what comes after a
    // restart are numbered on from the first part, which changes the numbers and checksums
    let end = all[all.len() - 30..all.len() - 2].to_vec();
    wait_until("the new audio", || {
        client.body().windows(end.len()).any(|w| w == end)
    })
    .await;
    let body = client.close();
    assert_eq!(&body[..4], b"fLaC");
    assert_eq!(&body[42..44], &[0xFF, 0xF8], "frames follow the header");
    assert!(body.len() >= 42 + second);
    assert_eq!(
        body.windows(4).filter(|w| w == b"fLaC").count(),
        1,
        "one header"
    );
}

#[tokio::test]
async fn pausing_and_resuming_before_anything_flows_is_harmless() {
    let (source, seen) = live_station(vec![OGG_440, OGG_880]).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(buffer(300)),
    )
    .await
    .unwrap();
    let control = relay.control().unwrap();
    control.pause().await;
    control.resume().await;
    control.resume().await; // twice is fine
    let (_, body, _) = ask_body(relay.url(), 100).await;
    assert_eq!(&body[..4], b"fLaC");
    assert!(seen.connections.load(Ordering::SeqCst) >= 1);
}

#[tokio::test]
async fn a_relay_without_a_buffer_cannot_be_paused() {
    let source = station("audio/mpeg", b"x").await;
    let relay = Relay::start_with(
        &source,
        Conversion::Passthrough,
        "audio/mpeg",
        LOOPBACK,
        None,
    )
    .await
    .unwrap();
    assert!(relay.control().is_none());
    assert!(relay.buffer().is_none(), "and it has no buffer to show");
    let source = station("audio/flac", CHAINED).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        None,
    )
    .await
    .unwrap();
    assert!(
        relay.control().is_none(),
        "unbuffered means there is nothing to pause"
    );
}

/// A buffer for the 3-second fixture: wait for `prefill_ms`, send `lead_ms` ahead of real time.
fn paced(prefill_ms: u64, lead_ms: u64) -> BufferConfig {
    BufferConfig {
        prefill: Duration::from_millis(prefill_ms),
        lead: Duration::from_millis(lead_ms),
        capacity: Duration::from_secs(5),
        give_up: Duration::from_millis(1500),
    }
}

/// A client that takes everything the relay gives, as fast as it comes, like a renderer filling
/// its buffer. What it has received so far can be looked at at any time.
struct Taker {
    received: Arc<std::sync::Mutex<Vec<u8>>>,
    task: tokio::task::JoinHandle<()>,
    connected: Instant,
    /// Set when the relay has ended the connection.
    ended: Arc<std::sync::atomic::AtomicBool>,
}

impl Taker {
    async fn connect(relay_url: &str) -> Taker {
        let mut socket = connect(relay_url, "GET", None).await;
        let received = Arc::new(std::sync::Mutex::new(Vec::new()));
        let shared = Arc::clone(&received);
        let ended = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ended_flag = Arc::clone(&ended);
        let task = tokio::spawn(async move {
            let mut buffer = [0u8; 4096];
            loop {
                match socket.read(&mut buffer).await {
                    Ok(0) | Err(_) => {
                        ended_flag.store(true, Ordering::SeqCst);
                        return;
                    }
                    Ok(n) => shared.lock().unwrap().extend_from_slice(&buffer[..n]),
                }
            }
        });
        Taker {
            received,
            task,
            connected: Instant::now(),
            ended,
        }
    }

    /// Whether the relay has ended the connection.
    fn ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }

    /// Goes away, as a renderer does when it restarts: the connection is closed.
    fn close(self) -> Vec<u8> {
        self.task.abort();
        self.body()
    }

    /// How long the first bytes of the body took.
    async fn time_to_first_bytes(&self) -> Duration {
        wait_until("the first bytes", || self.body().len() > 40).await;
        self.connected.elapsed()
    }

    /// The bytes of the stream received so far, without the HTTP headers.
    fn body(&self) -> Vec<u8> {
        let data = self.received.lock().unwrap();
        match data.windows(4).position(|w| w == b"\r\n\r\n") {
            Some(at) => data[at + 4..].to_vec(),
            None => Vec::new(),
        }
    }

    async fn wait_for_the_first_bytes(&self) {
        wait_until("the first bytes", || self.body().len() > 100).await;
    }
}

/// What the relay should send for the 3-second fixture, in all.
fn whole_stream() -> Vec<u8> {
    FlacRewrapper::new().push(TONE_3S).unwrap()
}

#[tokio::test]
async fn the_relay_keeps_a_cushion_instead_of_handing_everything_over_at_once() {
    // the station gives all 3 seconds at once, as a station does when a client connects
    let (source, _) = live_station(vec![TONE_3S]).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(1000, 500)),
    )
    .await
    .unwrap();
    let client = Taker::connect(relay.url()).await;
    client.wait_for_the_first_bytes().await;
    tokio::time::sleep(Duration::from_millis(600)).await;

    // about 0.5 s of lead and 0.6 s of playing have been sent: a little over a third
    let total = whole_stream().len();
    let received = client.body().len();
    assert!(
        received < total * 6 / 10,
        "received {received} of {total} bytes: not paced"
    );
    // and the rest, about 1.9 seconds, is still held back, not already in the renderer
    assert!(
        relay.buffered() >= Duration::from_millis(1200),
        "only {:?} held back",
        relay.buffered()
    );
    // the status adds what was sent ahead: about the lead of 0.5 seconds, nothing more
    let status = relay.buffer().expect("a buffered relay reports its buffer");
    assert!(
        status.ahead >= Duration::from_millis(200) && status.ahead <= Duration::from_millis(700),
        "{status:?}"
    );
    assert_eq!(status.target, Duration::from_millis(1000));
    assert_eq!(status.percent(), 100, "{status:?}");
    assert_eq!(relay.connections(), 1);
}

#[tokio::test]
async fn the_whole_stream_arrives_at_the_speed_it_plays() {
    let (source, _) = live_station(vec![TONE_3S]).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(500, 500)),
    )
    .await
    .unwrap();
    let started = Instant::now();
    let client = Taker::connect(relay.url()).await;
    let expected = whole_stream();
    wait_until("the whole stream", || client.body().len() >= expected.len()).await;
    let took = started.elapsed();
    assert_eq!(client.body(), expected, "every byte, in order");
    // 3 seconds of audio with 0.5 seconds of lead: about 2.5 seconds, not at once
    assert!(took >= Duration::from_millis(2000), "{took:?}: too fast");
    assert!(took <= Duration::from_secs(4), "{took:?}: too slow");
}

#[tokio::test]
async fn a_pause_empties_the_buffer_and_nothing_is_sent_or_read_meanwhile() {
    let (source, seen) = live_station(vec![TONE_3S]).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(1000, 500)),
    )
    .await
    .unwrap();
    let control = relay.control().unwrap();
    let client = Taker::connect(relay.url()).await;
    client.wait_for_the_first_bytes().await;
    tokio::time::sleep(Duration::from_millis(400)).await;

    control.pause().await;
    // a piece that was already on its way may still arrive
    tokio::time::sleep(Duration::from_millis(300)).await;
    let received_at_pause = client.body().len();
    // a live stream is not resumed from where it stopped: what was buffered is thrown away at
    // once, and the buffer shows empty
    assert_eq!(relay.buffered(), Duration::ZERO);
    let status = relay.buffer().unwrap();
    assert_eq!(
        (status.percent(), status.ahead),
        (0, Duration::ZERO),
        "{status:?}"
    );

    // a long pause: nothing is sent, nothing is read, and the buffer stays empty
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(
        relay.buffered(),
        Duration::ZERO,
        "nothing fills it while paused"
    );
    assert_eq!(relay.buffer().unwrap().percent(), 0);
    assert_eq!(
        client.body().len(),
        received_at_pause,
        "nothing is sent while paused"
    );
    assert_eq!(
        seen.connections.load(Ordering::SeqCst),
        1,
        "and the station is left alone"
    );

    // resumed: the stream starts again from the station, with a buffer that fills from empty
    control.resume().await;
    wait_until("the station to be asked again", || {
        seen.connections.load(Ordering::SeqCst) == 2
    })
    .await;
}

#[tokio::test]
async fn a_resume_starts_from_an_empty_buffer_and_waits_for_fresh_audio() {
    // the station is slow to answer again: the second connection delivers after a second
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let count = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&count);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let n = counted.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut buffer = [0u8; 2048];
                let _ = socket.read(&mut buffer).await;
                if n > 0 {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                let _ = socket
                    .write_all(b"HTTP/1.0 200 OK\r\nContent-Type: audio/flac\r\n\r\n")
                    .await;
                for piece in TONE_3S.chunks(777) {
                    let _ = socket.write_all(piece).await;
                }
                tokio::time::sleep(Duration::from_secs(30)).await;
            });
        }
    });
    let relay = Relay::start_with(
        &format!("http://127.0.0.1:{port}/live"),
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(1000, 500)),
    )
    .await
    .unwrap();
    let control = relay.control().unwrap();
    let first = Taker::connect(relay.url()).await;
    first.wait_for_the_first_bytes().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    control.pause().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        relay.buffered(),
        Duration::ZERO,
        "the pause emptied the buffer"
    );

    // resume: the buffer starts from empty and is not given the old audio back
    control.resume().await;
    assert_eq!(relay.buffered(), Duration::ZERO);
    assert_eq!(
        relay.buffer().unwrap().percent(),
        0,
        "the buffer meter starts from empty"
    );
    first.close();

    // the renderer asks for the stream again at once: it has to wait for fresh audio, which
    // only arrives when the slow station answers (about a second), and not get old audio
    let resumed = Instant::now();
    let second = Taker::connect(relay.url()).await;
    let waited = second.time_to_first_bytes().await;
    assert!(
        waited >= Duration::from_millis(800),
        "the stream started after {waited:?}: old audio must have been sent"
    );
    assert!(resumed.elapsed() < Duration::from_secs(6));
    assert_eq!(
        count.load(Ordering::SeqCst),
        2,
        "the station was asked again, once"
    );
}

#[tokio::test]
async fn a_renderer_that_connects_again_is_served_at_once_from_the_running_session() {
    let (source, seen) = live_station(vec![TONE_3S]).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(1000, 500)),
    )
    .await
    .unwrap();

    // the first connection starts the session, and waits for the first second of audio
    let first = Taker::connect(relay.url()).await;
    let waited = first.time_to_first_bytes().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let first_got = first.close();
    assert_eq!(&first_got[..4], b"fLaC");

    // the renderer comes back (it was restarted): no waiting, the header first, then audio
    let second = Taker::connect(relay.url()).await;
    let quick = second.time_to_first_bytes().await;
    assert!(
        quick < Duration::from_millis(500),
        "{quick:?} (the first connection took {waited:?})"
    );
    // the header comes first and the first frame a moment after it
    wait_until("the first frame", || second.body().len() >= 44).await;
    let got = second.close();
    assert_eq!(
        &got[..4],
        b"fLaC",
        "every connection starts with the header"
    );
    assert_eq!(&got[4..8], &[0x80, 0, 0, 34]);
    assert_eq!(
        &got[42..44],
        &[0xFF, 0xF8],
        "and then the audio goes on with a frame"
    );

    assert_eq!(relay.connections(), 2);
    assert_eq!(
        seen.connections.load(Ordering::SeqCst),
        1,
        "the station was asked once"
    );
}

#[tokio::test]
async fn a_renderer_that_reconnects_while_the_stream_plays_does_not_wait_for_the_full_prefill() {
    // some renderers close the connection and open it again at a song change; what is buffered
    // is less than the prefill by then, and waiting for the prefill again is a silence of that
    // length (the station sends 3 s here, and the prefill is 2.8 s)
    let (source, _seen) = live_station(vec![TONE_3S]).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(2800, 500)),
    )
    .await
    .unwrap();
    let first = Taker::connect(relay.url()).await;
    first.wait_for_the_first_bytes().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    first.close();

    let second = Taker::connect(relay.url()).await;
    let waited = second.time_to_first_bytes().await;
    assert!(
        waited < Duration::from_millis(1500),
        "the reconnection waited {waited:?}"
    );
    assert_eq!(&second.close()[..4], b"fLaC");
}

#[tokio::test]
async fn a_renderer_that_comes_back_after_a_pause_is_served_fresh_audio() {
    let (source, seen) = live_station(vec![TONE_3S, TONE_3S]).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(1000, 500)),
    )
    .await
    .unwrap();
    let control = relay.control().unwrap();
    let first = Taker::connect(relay.url()).await;
    first.wait_for_the_first_bytes().await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    // paused, and the renderer lets go of the stream as a restarting renderer does
    control.pause().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    first.close();
    assert_eq!(
        relay.buffered(),
        Duration::ZERO,
        "the pause emptied the buffer"
    );

    // resumed: the relay throws the old audio away and reconnects to the station once; the
    // renderer comes back, and is served as soon as the fresh audio fills the buffer
    control.resume().await;
    let second = Taker::connect(relay.url()).await;
    let quick = second.time_to_first_bytes().await;
    assert!(quick < Duration::from_millis(500), "{quick:?}");
    wait_until("the station to be asked again", || {
        seen.connections.load(Ordering::SeqCst) == 2
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        seen.connections.load(Ordering::SeqCst),
        2,
        "once for the pause, not once per connection"
    );
    assert_eq!(relay.connections(), 2);
}

#[tokio::test]
async fn when_the_station_has_stayed_away_a_returning_renderer_gets_a_new_try() {
    let (source, seen) = station_with_parts_seen(vec![OGG_440]).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(300, 100)),
    )
    .await
    .unwrap();
    // the first renderer connection gets the audio, and then the stream ends (give up: 1.5 s)
    let started = Instant::now();
    let answer = tokio::time::timeout(Duration::from_secs(15), ask(relay.url(), "GET", None))
        .await
        .expect("the stream ends");
    assert!(started.elapsed() >= Duration::from_secs(1));
    assert!(split(&answer).1.starts_with(b"fLaC"));

    // the session is over: a returning renderer starts a new one, which asks the station again
    // (the station is gone, so that is a bad gateway, and not a hang on a dead session)
    let answer = tokio::time::timeout(Duration::from_secs(5), ask(relay.url(), "GET", None))
        .await
        .expect("an answer");
    assert!(
        String::from_utf8_lossy(&answer).starts_with("HTTP/1.0 502"),
        "{:?}",
        &answer[..20.min(answer.len())]
    );
    assert!(seen.connections.load(Ordering::SeqCst) >= 2);
}

/// A station that serves each part once and then refuses connections, and how many times it was
/// asked.
async fn station_with_parts_seen(parts: Vec<&'static [u8]>) -> (String, Arc<Seen>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Seen::default());
    let shared = Arc::clone(&seen);
    let held = Arc::new(std::sync::Mutex::new(Some(listener)));
    let listener_slot = Arc::clone(&held);
    tokio::spawn(async move {
        let mut served = 0;
        loop {
            let Some(listener) = listener_slot.lock().unwrap().take() else {
                return;
            };
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            shared.connections.fetch_add(1, Ordering::SeqCst);
            let part = parts.get(served).copied();
            served += 1;
            if part.is_none() {
                // refuse from now on: the listener is not put back, and goes away here
                return;
            }
            *listener_slot.lock().unwrap() = Some(listener);
            tokio::spawn(async move {
                let mut buffer = [0u8; 2048];
                let _ = socket.read(&mut buffer).await;
                let _ = socket
                    .write_all(b"HTTP/1.0 200 OK\r\nContent-Type: audio/flac\r\n\r\n")
                    .await;
                if let Some(part) = part {
                    let _ = socket.write_all(part).await;
                }
            });
        }
    });
    (format!("http://127.0.0.1:{port}/live"), seen)
}

#[tokio::test]
async fn the_buffer_starts_to_fill_when_the_relay_is_created_before_any_renderer_asks() {
    let (source, seen) = live_station(vec![TONE_3S]).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(1000, 500)),
    )
    .await
    .unwrap();
    let control = relay.control().unwrap();
    // at the moment it is created the buffer is empty, and it is there to be looked at
    let first = control.status();
    assert!(first.percent() <= 100);
    assert_eq!(first.target, Duration::from_millis(1000));

    // without a renderer, the relay has already connected to the station and is filling
    wait_until("the buffer to fill", || control.status().percent() == 100).await;
    assert_eq!(relay.connections(), 0, "no renderer has connected");
    assert_eq!(
        seen.connections.load(Ordering::SeqCst),
        1,
        "one connection to the station"
    );

    // the renderer that comes later finds the buffer full, and does not wait for it
    let client = Taker::connect(relay.url()).await;
    let quick = client.time_to_first_bytes().await;
    assert!(quick < Duration::from_millis(400), "{quick:?}");
    assert_eq!(
        seen.connections.load(Ordering::SeqCst),
        1,
        "the station was not asked again"
    );
}

#[tokio::test]
async fn a_station_that_cannot_be_reached_yet_is_reported_by_the_renderers_request() {
    // the early attempt fails quietly; the renderer's request tries again and says so
    let relay = Relay::start_with(
        "http://127.0.0.1:1/live",
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(500, 200)),
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(relay.control().unwrap().status().percent(), 0);
    let answer = ask(relay.url(), "GET", None).await;
    assert!(String::from_utf8_lossy(&answer).starts_with("HTTP/1.0 502"));
}

#[tokio::test]
async fn the_status_of_the_control_and_of_the_relay_agree() {
    let (source, _) = live_station(vec![TONE_3S]).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(1000, 500)),
    )
    .await
    .unwrap();
    let control = relay.control().unwrap();
    wait_until("the buffer to fill", || control.status().percent() == 100).await;
    assert_eq!(
        relay.buffer().unwrap().percent(),
        control.status().percent()
    );
    assert_eq!(relay.buffer().unwrap().target, control.status().target);
}

#[tokio::test]
async fn the_address_of_the_relay_works_with_any_query_and_only_with_its_own_path() {
    let (source, _) = live_station(vec![TONE_3S]).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(300, 100)),
    )
    .await
    .unwrap();
    let path = url::Url::parse(relay.url()).unwrap().path().to_string();
    for suffix in ["?start=1", "?start=2&x=y"] {
        let answer = ask(relay.url(), "HEAD", Some(&format!("{path}{suffix}"))).await;
        assert!(
            String::from_utf8_lossy(&answer).starts_with("HTTP/1.0 200"),
            "{suffix}"
        );
    }
    // the query does not open other paths
    for wrong in ["/other.flac?start=1", "/?".to_string().as_str()] {
        let answer = ask(relay.url(), "HEAD", Some(wrong)).await;
        assert!(
            String::from_utf8_lossy(&answer).starts_with("HTTP/1.0 404"),
            "{wrong}"
        );
    }
}

#[tokio::test]
async fn every_start_gets_a_new_address_for_the_same_stream() {
    let (source, _) = live_station(vec![TONE_3S]).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(300, 100)),
    )
    .await
    .unwrap();
    let control = relay.control().unwrap();
    let (first, second) = (control.fresh_url(), control.fresh_url());
    assert_eq!(first, format!("{}?start=1", relay.url()));
    assert_eq!(second, format!("{}?start=2", relay.url()));
    assert_ne!(
        first, second,
        "the renderer must see a new address each time"
    );
    // and each of them is the stream
    wait_until("the buffer to fill", || control.status().percent() == 100).await;
    let client = Taker::connect(&second).await;
    client.wait_for_the_first_bytes().await;
    assert_eq!(&client.body()[..4], b"fLaC");
}

#[tokio::test]
async fn a_resume_ends_the_connection_of_the_paused_renderer() {
    let (source, _) = live_station(vec![TONE_3S, TONE_3S]).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(1000, 500)),
    )
    .await
    .unwrap();
    let control = relay.control().unwrap();
    let paused = Taker::connect(relay.url()).await;
    paused.wait_for_the_first_bytes().await;
    control.pause().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!paused.ended(), "a paused renderer keeps its connection");

    // resumed: the old connection must not stay open, or the renderer could go on reading it
    control.resume().await;
    wait_until("the old connection to end", || paused.ended()).await;
    // and a renderer that asks again with the fresh address is served
    let fresh = Taker::connect(&control.fresh_url()).await;
    fresh.wait_for_the_first_bytes().await;
    assert_eq!(&fresh.body()[..4], b"fLaC");
}

#[tokio::test]
async fn the_relay_knows_the_song_the_station_announced_before_anyone_listens() {
    let (source, _) = live_station(vec![SONGS]).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(300, 200)),
    )
    .await
    .unwrap();
    let control = relay.control().unwrap();
    // the station sent both songs at once: the one announced last is at the live edge
    let song = control.wait_for_track(Duration::from_secs(3)).await;
    assert!(song.is_some());
    wait_until("the second song", || {
        control.latest_track().and_then(|t| t.headline()).as_deref()
            == Some("Three Days Grace - Break")
    })
    .await;
    // but nothing is heard yet: no renderer is listening
    assert_eq!(control.track(), None);
}

#[tokio::test]
async fn a_song_is_shown_when_it_is_heard_and_not_when_it_arrives() {
    let (source, _) = live_station(vec![SONGS]).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(300, 200)),
    )
    .await
    .unwrap();
    let control = relay.control().unwrap();
    wait_until("both songs to be announced", || {
        control.latest_track().and_then(|t| t.headline()).as_deref()
            == Some("Three Days Grace - Break")
    })
    .await;

    let client = Taker::connect(relay.url()).await;
    client.wait_for_the_first_bytes().await;
    tokio::time::sleep(Duration::from_millis(120)).await;
    // the first song plays now. The second has long arrived, and must not be shown yet
    let heard = control.track().expect("the first song");
    assert_eq!(
        heard.headline().as_deref(),
        Some("Thompson Twins – Hold Me Now")
    );
    assert_eq!(heard.album.as_deref(), Some("Greatest Hits"));
    assert_eq!(heard.date.as_deref(), Some("1996"));
    assert_eq!(heard.genre.as_deref(), Some("Pop Rock"));

    // after the first 0.4 seconds the second song is heard
    tokio::time::sleep(Duration::from_millis(700)).await;
    let heard = control.track().expect("the second song");
    assert_eq!(
        heard.headline().as_deref(),
        Some("Three Days Grace - Break")
    );
}

#[tokio::test]
async fn a_stream_that_says_nothing_about_its_songs_has_none() {
    let (source, _) = live_station(vec![TONE_3S]).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(300, 200)),
    )
    .await
    .unwrap();
    let control = relay.control().unwrap();
    let client = Taker::connect(relay.url()).await;
    client.wait_for_the_first_bytes().await;
    assert_eq!(
        control.wait_for_track(Duration::from_millis(500)).await,
        None
    );
    assert_eq!(control.track(), None);
}

#[tokio::test]
async fn a_pause_and_a_resume_forget_the_song() {
    let (source, _) = live_station(vec![SONGS]).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(300, 200)),
    )
    .await
    .unwrap();
    let control = relay.control().unwrap();
    let client = Taker::connect(relay.url()).await;
    client.wait_for_the_first_bytes().await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(control.track().is_some());
    // the stream is paused: the song that was heard is not heard any more
    control.pause().await;
    assert_eq!(control.track(), None);
    assert_eq!(control.latest_track(), None);
}

/// A relay with the two songs of the fixture read in, and the second one announced.
async fn relay_with_two_songs() -> (Relay, streamer_core::stream::RelayControl) {
    let (source, _) = live_station(vec![SONGS]).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(300, 200)),
    )
    .await
    .unwrap();
    let control = relay.control().unwrap();
    wait_until("both songs to be announced", || {
        control.latest_track().and_then(|t| t.headline()).as_deref()
            == Some("Three Days Grace - Break")
    })
    .await;
    (relay, control)
}

#[tokio::test]
async fn the_stream_ends_where_the_next_song_starts_when_the_renderer_was_told() {
    let (relay, control) = relay_with_two_songs().await;
    let next = control.prepare_handoff(&control.latest_track().unwrap());

    let first = Taker::connect(relay.url()).await;
    wait_until("the stream to end at the song change", || first.ended()).await;
    assert_eq!(control.handoffs_done(), 1);

    // the address it was given carries on from that very place: a header, and the second song
    let second = Taker::connect(&next).await;
    let whole = whole_stream_of(SONGS);
    wait_until("the second song", || {
        first.body().len() + second.body().len() >= whole.len() + 42
    })
    .await;
    let (before, after) = (first.close(), second.close());
    assert_eq!(
        &after[..4],
        b"fLaC",
        "the new connection starts with the header"
    );
    assert_eq!(
        before.len() + after.len() - 42,
        whole.len(),
        "all the audio, nothing lost and nothing repeated"
    );
    assert_eq!(&before[..], &whole[..before.len()]);
}

#[tokio::test]
async fn the_stream_is_not_cut_for_a_song_that_the_renderer_was_not_told() {
    let (relay, _control) = relay_with_two_songs().await;
    let client = Taker::connect(relay.url()).await;
    let whole = whole_stream_of(SONGS);
    wait_until("everything", || client.body().len() >= whole.len()).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        !client.ended(),
        "the relay goes on, and only the title is old"
    );
}

#[tokio::test]
async fn a_change_that_was_given_up_does_not_cut_the_stream() {
    let (relay, control) = relay_with_two_songs().await;
    control.prepare_handoff(&control.latest_track().unwrap());
    control.cancel_handoff();
    let client = Taker::connect(relay.url()).await;
    let whole = whole_stream_of(SONGS);
    wait_until("everything", || client.body().len() >= whole.len()).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!client.ended());
    assert_eq!(control.handoffs_done(), 0);
}

#[tokio::test]
async fn a_request_for_the_next_song_waits_for_the_stream_to_reach_it() {
    let (relay, control) = relay_with_two_songs().await;
    let next = control.prepare_handoff(&control.latest_track().unwrap());

    // the renderer asks for the next song at once, as soon as it is told: nothing is sent, and
    // the song that plays is not cut
    let early = Taker::connect(&next).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(early.body().is_empty(), "it waits for its song");

    let current = Taker::connect(relay.url()).await;
    wait_until("the song to end", || current.ended()).await;
    wait_until("the next song to start", || early.body().len() > 100).await;
    assert_eq!(&early.body()[..4], b"fLaC");
    let heard = current.close();
    assert!(heard.len() > 42, "the first song was played to its end");
}

#[tokio::test]
async fn a_request_for_the_next_song_is_served_when_the_connection_before_it_went_away() {
    let (relay, control) = relay_with_two_songs().await;
    // the song that was prepared never comes, so the stream is not cut for it
    let next = control.prepare_handoff(&streamer_core::stream::TrackInfo {
        artist: Some("Someone Else".to_string()),
        title: Some("Another Song".to_string()),
        ..Default::default()
    });
    let current = Taker::connect(relay.url()).await;
    wait_until("the stream to be sent", || current.body().len() > 100).await;
    let early = Taker::connect(&next).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(
        early.body().is_empty(),
        "it waits while the other one sends"
    );

    // the renderer closes the connection that was to end at the song
    current.close();
    // answered: the response starts (the audio itself follows when the buffer holds some)
    wait_until("the answer", || {
        early.received.lock().unwrap().starts_with(b"HTTP/1.0 200")
    })
    .await;
}

/// What the relay sends for a whole fixture: the header and every frame.
fn whole_stream_of(ogg: &[u8]) -> Vec<u8> {
    FlacRewrapper::new().push(ogg).unwrap()
}

#[tokio::test]
async fn the_stream_is_cut_only_for_the_song_that_was_prepared() {
    let (relay, control) = relay_with_two_songs().await;
    // told about some other song than the one that comes
    control.prepare_handoff(&streamer_core::stream::TrackInfo {
        artist: Some("Someone Else".to_string()),
        title: Some("Another Song".to_string()),
        ..Default::default()
    });
    let client = Taker::connect(relay.url()).await;
    let whole = whole_stream_of(SONGS);
    wait_until("everything", || client.body().len() >= whole.len()).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!client.ended());
    assert_eq!(control.handoffs_done(), 0);
}

#[tokio::test]
async fn a_relay_nobody_has_connected_to_fills_its_buffer_and_says_when_it_is_ready() {
    let (source, _seen) = live_station(vec![TONE_3S]).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(1000, 500)),
    )
    .await
    .unwrap();
    let control = relay.control().unwrap();
    control
        .wait_until_ready(Duration::from_secs(10))
        .await
        .expect("the buffer fills without a renderer");
    assert_eq!(relay.connections(), 0, "no renderer was needed");
}

#[tokio::test]
async fn a_station_that_cannot_be_reached_is_reported_while_waiting_for_the_buffer() {
    let relay = Relay::start_with(
        "http://127.0.0.1:1/live",
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(1000, 500)),
    )
    .await
    .unwrap();
    let control = relay.control().unwrap();
    let started = Instant::now();
    let result = control.wait_until_ready(Duration::from_secs(10)).await;
    assert!(result.is_err());
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "reported at once, not after the limit"
    );
}

#[tokio::test]
async fn a_relay_with_a_closed_gate_lets_the_renderer_in_when_it_is_opened() {
    let (source, _seen) = live_station(vec![TONE_3S]).await;
    let relay = Relay::start_with(
        &source,
        Conversion::OggFlacToFlac,
        "audio/flac",
        LOOPBACK,
        Some(paced(500, 500)),
    )
    .await
    .unwrap();
    let control = relay.control().unwrap();
    control
        .wait_until_ready(Duration::from_secs(10))
        .await
        .unwrap();
    control.close_gate();
    let renderer = Taker::connect(relay.url()).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        renderer.received.lock().unwrap().is_empty(),
        "nothing is answered while the gate is closed"
    );
    assert!(!control.is_sending());
    control.open_gate();
    wait_until("the stream", || renderer.body().len() > 100).await;
    assert_eq!(&renderer.body()[..4], b"fLaC");
    assert!(control.wait_until_sending(Duration::from_secs(1)).await);
}

#[tokio::test]
async fn ending_the_stream_stops_what_is_sent_between_two_frames() {
    let (relay, control) = relay_with_two_songs().await;
    let renderer = Taker::connect(relay.url()).await;
    wait_until("some audio", || renderer.body().len() > 100).await;
    control.end_stream();
    wait_until("the end of the stream", || renderer.ended()).await;
    assert!(control.is_retired());
    assert!(control.wait_until_idle(Duration::from_secs(2)).await);
    // what arrived is whole frames of the converted stream, from its start
    let whole = whole_stream_of(SONGS);
    let got = renderer.body();
    assert_eq!(&got[..], &whole[..got.len()]);
}
