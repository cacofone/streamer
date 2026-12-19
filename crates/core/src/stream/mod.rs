//! Internet radio streams: fetching them, recognizing what they are, decoding them and serving
//! them to renderers as one stream of PCM.
//!
//! - [`client`] fetches a stream over `http` or `https`, following redirects.
//! - [`ogg`] and [`flac`] read Ogg pages and turn an Ogg FLAC stream into a plain FLAC stream
//!   without touching the audio (see [`flac::FlacRewrapper`]).
//! - [`probe()`] reads the start of a stream and reports its container, sample rate, bit depth and
//!   bitrate.
//! - [`decode`] turns a station's stream (FLAC, Ogg FLAC, MP3 or AAC) into samples.
//! - [`pcm`] is the format that is sent to a renderer: PCM in a WAV container.
//! - [`live`] keeps one station's decoded audio in a buffer, and reconnects when it drops.
//! - [`fifo`] is the buffer between a station and a renderer, counted in seconds of audio.
//! - [`lag`] measures how far behind the relay the renderer plays.
//! - [`tags`] reads what a station says about the song that is playing.
//! - [`wavrelay`] is a small server on the local network that serves the endless WAV stream to
//!   the renderer, and goes over from one station to another inside it.

pub(crate) mod background;
pub mod client;
pub mod decode;
pub mod fifo;
pub mod flac;
pub mod lag;
pub mod live;
pub mod ogg;
pub mod pcm;
pub mod probe;
pub mod tags;
pub mod wavrelay;

pub use client::StreamClient;
pub use client::StreamResponse;
pub use flac::FlacRewrapper;
pub use flac::FlacStreamInfo;
pub use probe::{Container, ProbeOptions, StreamInfo, probe};
pub use tags::TrackInfo;
pub(crate) use tags::clean_value;

/// Why a stream could not be fetched, read or served.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StreamError {
    /// The URL cannot be used.
    #[error("invalid stream URL")]
    InvalidUrl,
    /// The URL is not `http` or `https`.
    #[error("unsupported URL scheme (only http and https are supported)")]
    UnsupportedScheme,
    /// The secure connection could not be set up.
    #[error("TLS error: {0}")]
    Tls(String),
    /// The connection failed.
    #[error("connection failed: {0}")]
    Connect(String),
    /// The server did not answer in time.
    #[error("timed out")]
    Timeout,
    /// The server answered with a status other than success.
    #[error("HTTP status {0}")]
    Status(u16),
    /// Too many redirects.
    #[error("too many redirects")]
    Redirects,
    /// The server sent something that is not understood.
    #[error("protocol error: {0}")]
    Protocol(String),
    /// The stream is not Ogg FLAC.
    #[error("the stream is not Ogg FLAC")]
    NotOggFlac,
    /// Data kept coming but no FLAC header was found in it.
    #[error("no FLAC header in the stream")]
    NoHeader,
    /// A local network problem (the relay).
    #[error("network error: {0}")]
    Io(String),
}
