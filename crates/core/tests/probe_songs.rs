//! Whether a stream names its songs, as the check finds out: by reading the start of the stream.
#![allow(clippy::unwrap_used)] // an integration test fails by panicking

use streamer_core::stream::probe::{ProbeOptions, probe};
use streamer_core::stream::{Container, StreamClient};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const SONGS: &[u8] = include_bytes!("fixtures/flac/songs.oga");
const SONG_2: &[u8] = include_bytes!("fixtures/flac/song2.oga");
/// An Ogg FLAC stream with nothing but an encoder tag.
const NO_SONG: &[u8] = include_bytes!("fixtures/flac/tone440.oga");
const PLAIN_FLAC: &[u8] = include_bytes!("fixtures/flac/tone440.flac");

/// A station that answers every request with this body.
async fn station(body: &'static [u8]) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buffer = [0u8; 2048];
                let _ = socket.read(&mut buffer).await;
                let _ = socket
                    .write_all(b"HTTP/1.0 200 OK\r\nContent-Type: audio/ogg\r\n\r\n")
                    .await;
                let _ = socket.write_all(body).await;
            });
        }
    });
    format!("http://127.0.0.1:{port}/live")
}

async fn look(body: &'static [u8]) -> streamer_core::stream::probe::StreamInfo {
    let url = station(body).await;
    let client = StreamClient::new().unwrap();
    probe(&client, &url, &ProbeOptions::default())
        .await
        .unwrap()
}

#[tokio::test]
async fn a_stream_that_says_what_the_song_is_names_its_songs() {
    let info = look(SONGS).await;
    assert_eq!(info.container, Container::OggFlac);
    assert_eq!(info.names_songs(), Some(true));
    // the song that it announced last: the live edge
    let track = info.track.expect("a song");
    assert_eq!(
        track.headline().as_deref(),
        Some("Three Days Grace - Break")
    );
}

#[tokio::test]
async fn a_single_song_with_artist_and_title_is_read() {
    let info = look(SONG_2).await;
    assert_eq!(info.names_songs(), Some(true));
    let info = look(include_bytes!("fixtures/flac/song1.oga")).await;
    let track = info.track.expect("a song");
    assert_eq!(track.artist.as_deref(), Some("Thompson Twins"));
    assert_eq!(track.album.as_deref(), Some("Greatest Hits"));
}

#[tokio::test]
async fn a_stream_with_only_an_encoder_tag_does_not_name_its_songs() {
    let info = look(NO_SONG).await;
    assert_eq!(info.container, Container::OggFlac);
    assert_eq!(info.names_songs(), Some(false));
    assert!(info.track.is_none());
}

#[tokio::test]
async fn a_kind_of_stream_that_is_not_looked_at_says_nothing() {
    let info = look(PLAIN_FLAC).await;
    assert_eq!(info.container, Container::PlainFlac);
    assert_eq!(info.names_songs(), None, "neither yes nor no");
}
