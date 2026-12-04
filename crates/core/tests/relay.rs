//! The relay against a fake station: a renderer asks the relay, the relay asks the station and
//! passes the stream on converted, buffered, and reconnecting when the station drops.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use streamer_core::stream::{BufferConfig, Conversion, Relay};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const OGG_440: &[u8] = include_bytes!("fixtures/flac/tone440.oga");
const OGG_880: &[u8] = include_bytes!("fixtures/flac/tone880.oga");
const CHAINED: &[u8] = include_bytes!("fixtures/flac/chained.oga");
const FLAC_440: &[u8] = include_bytes!("fixtures/flac/tone440.flac");
const FLAC_880: &[u8] = include_bytes!("fixtures/flac/tone880.flac");
const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

/// Each fixture is 0.4 seconds of audio.
fn buffer(prefill_ms: u64) -> BufferConfig {
    BufferConfig {
        prefill: Duration::from_millis(prefill_ms),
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
    let path = path_override.unwrap_or(url.path());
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
    assert_eq!(&body[42..], frames_440_880);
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
    assert_eq!(
        &body[42..],
        expected,
        "all audio, in order, with nothing lost or repeated"
    );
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
