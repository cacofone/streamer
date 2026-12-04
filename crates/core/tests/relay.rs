//! The relay against a fake station: a renderer asks the relay, the relay asks the station and
//! passes the stream on converted.

use std::net::{IpAddr, Ipv4Addr};

use streamer_core::stream::{Conversion, Relay};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const CHAINED: &[u8] = include_bytes!("fixtures/flac/chained.oga");
const FLAC_440: &[u8] = include_bytes!("fixtures/flac/tone440.flac");
const FLAC_880: &[u8] = include_bytes!("fixtures/flac/tone880.flac");
const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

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

/// A station that answers every request with the same body, then closes the connection.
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
                // in small pieces, as a live stream arrives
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

/// Sends a request to the relay and returns everything it answers.
async fn ask(relay_url: &str, method: &str, path_override: Option<&str>) -> Vec<u8> {
    let url = url::Url::parse(relay_url).unwrap();
    let mut socket = TcpStream::connect((url.host_str().unwrap(), url.port().unwrap()))
        .await
        .unwrap();
    let path = path_override.unwrap_or(url.path());
    socket
        .write_all(format!("{method} {path} HTTP/1.0\r\nHost: x\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut out = Vec::new();
    socket.read_to_end(&mut out).await.unwrap();
    out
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
    let relay = Relay::start(&source, Conversion::OggFlacToFlac, "audio/flac", LOOPBACK)
        .await
        .unwrap();
    assert!(relay.url().starts_with("http://127.0.0.1:"));
    assert!(relay.url().ends_with(".flac"));

    let answer = ask(relay.url(), "GET", None).await;
    let (head, body) = split(&answer);
    assert!(head.starts_with("HTTP/1.0 200 OK"), "{head}");
    assert!(head.contains("Content-Type: audio/flac"));
    assert_eq!(&body[..4], b"fLaC");
    let expected = [frames(FLAC_440), frames(FLAC_880)].concat();
    assert_eq!(&body[42..], expected);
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
async fn passthrough_gives_the_bytes_unchanged() {
    let source = station("audio/mpeg", b"0123456789abcdef").await;
    let relay = Relay::start(&source, Conversion::Passthrough, "audio/mpeg", LOOPBACK)
        .await
        .unwrap();
    let answer = ask(relay.url(), "GET", None).await;
    assert_eq!(split(&answer).1, b"0123456789abcdef");
}

#[tokio::test]
async fn a_station_that_is_down_gives_a_bad_gateway() {
    // nothing listens on this port
    let relay = Relay::start(
        "http://127.0.0.1:1/live",
        Conversion::Passthrough,
        "audio/mpeg",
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
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(TcpStream::connect(address).await.is_err());
}
