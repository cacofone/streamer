//! What the probe reads of a stream beyond its start: the bitrate it measures, and a stream that
//! sends nothing.
#![allow(clippy::unwrap_used)] // an integration test fails by panicking

use std::time::Duration;

use streamer_core::stream::probe::{ProbeOptions, probe};
use streamer_core::stream::{Container, StreamClient, StreamError};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// A station that sends `first` at once and then `chunk` bytes every 50 ms, for as long as it is
/// listened to. With `chunk` of 0 it answers and sends nothing.
async fn station(first: Vec<u8>, chunk: usize) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let first = first.clone();
            tokio::spawn(async move {
                let mut buffer = [0u8; 2048];
                let _ = socket.read(&mut buffer).await;
                let _ = socket
                    .write_all(b"HTTP/1.0 200 OK\r\nContent-Type: audio/mpeg\r\n\r\n")
                    .await;
                if chunk == 0 {
                    // nothing to send, and the answer ends
                    return;
                }
                if socket.write_all(&first).await.is_err() {
                    return;
                }
                let block = vec![0u8; chunk];
                while socket.write_all(&block).await.is_ok() {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            });
        }
    });
    format!("http://127.0.0.1:{port}/live")
}

#[tokio::test]
async fn a_stream_that_sends_nothing_is_an_error() {
    let url = station(Vec::new(), 0).await;
    let client = StreamClient::new().unwrap();
    let error = probe(&client, &url, &ProbeOptions::default())
        .await
        .unwrap_err();
    assert!(matches!(error, StreamError::Protocol(_)), "{error:?}");
}

#[tokio::test]
async fn the_bitrate_is_measured_after_the_warm_up() {
    // the start of an MP3 stream, then 4 kB every 50 ms: about 640 kbit/s
    let mut first = b"ID3".to_vec();
    first.resize(33 * 1024, 0);
    let url = station(first, 4096).await;
    let client = StreamClient::new().unwrap();
    let options = ProbeOptions {
        measure: Some(Duration::from_millis(3500)),
        timeout: Duration::from_secs(10),
    };
    let info = probe(&client, &url, &options).await.unwrap();
    assert_eq!(info.container, Container::Mp3);
    let kbps = info.bitrate_kbps.expect("a bitrate was measured");
    assert!((400..=900).contains(&kbps), "{kbps} kbit/s");
}
