//! Internet radio streams: fetching them, recognizing what they are, and re-wrapping them for
//! renderers that cannot play them as they are.
//!
//! - [`client`] fetches a stream over `http` or `https`, following redirects.
//! - [`ogg`] and [`flac`] read Ogg pages and turn an Ogg FLAC stream into a plain FLAC stream
//!   without touching the audio (see [`flac::FlacRewrapper`]).
//! - [`probe()`] reads the start of a stream and reports its container, sample rate, bit depth and
//!   bitrate.
//! - [`plan`] decides, from what a renderer can play, whether a stream goes to it as it is or
//!   through a [`relay`].
//! - [`fifo`] is the buffer between a station and a renderer, counted in seconds of audio.
//! - [`tags`] reads what a station says about the song that is playing.
//! - [`relay`] is a small server on the local network that serves a converted stream to one
//!   renderer.

pub mod client;
pub mod fifo;
pub mod flac;
pub mod ogg;
pub mod plan;
pub mod probe;
pub mod relay;
pub mod tags;

pub use client::{StreamClient, StreamResponse};
pub use flac::{FlacRewrapper, FlacStreamInfo};
pub use plan::{Plan, decide};
pub use probe::{Container, ProbeOptions, StreamInfo, probe};
pub use relay::{BufferConfig, BufferStatus, Conversion, Relay, RelayControl};
pub use tags::{TrackInfo, clean_value};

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
