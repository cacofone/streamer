//! What the stream client makes of the answers of a server: redirects, refusals and broken bodies.
#![allow(clippy::unwrap_used)] // an integration test fails by panicking

use streamer_core::stream::{StreamClient, StreamError};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// A server that gives each request the next of `answers`, as the bytes of a response (the last
/// one again when they run out).
async fn server(answers: Vec<String>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut next = 0;
        while let Ok((mut socket, _)) = listener.accept().await {
            let answer = answers[next.min(answers.len() - 1)].clone();
            next += 1;
            tokio::spawn(async move {
                let mut buffer = [0u8; 2048];
                let _ = socket.read(&mut buffer).await;
                let _ = socket.write_all(answer.as_bytes()).await;
            });
        }
    });
    format!("http://127.0.0.1:{port}")
}

async fn get(url: &str) -> Result<streamer_core::stream::StreamResponse, StreamError> {
    StreamClient::new().unwrap().get(url).await
}

#[tokio::test]
async fn a_redirect_is_followed_to_the_answer() {
    let base = server(vec![
        "HTTP/1.0 302 Found\r\nLocation: /there\r\n\r\n".into(),
        "HTTP/1.0 200 OK\r\nContent-Type: audio/mpeg\r\n\r\nabc".into(),
    ])
    .await;
    let mut response = get(&format!("{base}/here")).await.unwrap();
    assert_eq!(response.url.path(), "/there");
    assert_eq!(response.content_type.as_deref(), Some("audio/mpeg"));
    assert_eq!(&response.chunk().await.unwrap().unwrap()[..], b"abc");
    assert!(response.chunk().await.unwrap().is_none());
}

#[tokio::test]
async fn a_redirect_that_goes_nowhere_is_an_error() {
    let base = server(vec!["HTTP/1.0 302 Found\r\n\r\n".into()]).await;
    let error = get(&base).await.unwrap_err();
    assert!(
        matches!(&error, StreamError::Protocol(t) if t.contains("without a location")),
        "{error}"
    );
    let base = server(vec![
        "HTTP/1.0 302 Found\r\nLocation: http://[::1\r\n\r\n".into(),
    ])
    .await;
    let error = get(&base).await.unwrap_err();
    assert!(
        matches!(&error, StreamError::Protocol(t) if t.contains("invalid redirect")),
        "{error}"
    );
}

#[tokio::test]
async fn redirects_that_never_end_are_stopped() {
    let base = server(vec![
        "HTTP/1.0 302 Found\r\nLocation: /again\r\n\r\n".into(),
    ])
    .await;
    assert!(matches!(
        get(&base).await.unwrap_err(),
        StreamError::Redirects
    ));
}

#[tokio::test]
async fn a_status_that_is_not_success_is_the_error() {
    let base = server(vec!["HTTP/1.0 404 Not Found\r\n\r\n".into()]).await;
    assert!(matches!(
        get(&base).await.unwrap_err(),
        StreamError::Status(404)
    ));
}

#[tokio::test]
async fn a_redirect_to_another_kind_of_address_is_refused() {
    let base = server(vec![
        "HTTP/1.0 302 Found\r\nLocation: ftp://example.org/x\r\n\r\n".into(),
    ])
    .await;
    assert!(matches!(
        get(&base).await.unwrap_err(),
        StreamError::UnsupportedScheme
    ));
}

#[tokio::test]
async fn a_body_that_breaks_off_is_a_protocol_error() {
    // it promises 100 bytes, sends 3, and closes
    let base = server(vec![
        "HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nabc".into(),
    ])
    .await;
    let mut response = get(&base).await.unwrap();
    assert_eq!(&response.chunk().await.unwrap().unwrap()[..], b"abc");
    let error = response.chunk().await.unwrap_err();
    assert!(matches!(error, StreamError::Protocol(_)), "{error}");
}

#[tokio::test]
async fn a_server_that_sends_garbage_is_a_protocol_error() {
    let base = server(vec!["this is not http\r\n\r\n".into()]).await;
    let error = get(&base).await.unwrap_err();
    assert!(matches!(error, StreamError::Protocol(_)), "{error}");
}
