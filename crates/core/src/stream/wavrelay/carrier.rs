//! What carries the stream to whoever plays it: the one thing the relay core does not know.
//!
//! The relay (see [`super`]) fills an endless WAV, switches stations inside it, and keeps count
//! of what it has sent. It does not know how a renderer reaches it. A [`Carrier`] does: it
//! gives the address that the renderer is told, and hands over each connection that comes to
//! it, as a [`Link`]. The relay serves a link the same way whatever carries it.
//!
//! - `HttpCarrier` (see [`super::http`]) is how a speaker on the network asks for the stream.
//! - A carrier made in memory is for a sound card of this computer, with no socket in between.
//!
//! A new way to reach a player is a new `Carrier`; the relay, the session and the player do not
//! change.

use std::future::Future;
use std::pin::Pin;

use tokio::io::{AsyncRead, AsyncWrite};

use crate::stream::StreamError;

/// A boxed future, so that [`Carrier`] and [`Link`] can be used as trait objects.
pub(crate) type Boxed<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The bytes of one connection, both ways.
pub(crate) trait Io: AsyncRead + AsyncWrite + Unpin + Send {}

impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// What a player asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Method {
    /// The stream itself.
    Get,
    /// Only how the stream would be answered.
    Head,
    /// Something else, which is refused.
    Other,
}

/// The request of one connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Request {
    /// What is asked.
    pub(crate) method: Method,
    /// The path of the stream with its query (`/stream.wav?next=2`).
    pub(crate) target: String,
    /// The rest of the request as one line of text, for the log.
    pub(crate) details: String,
}

/// How a request is answered before the stream, if it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reply {
    /// The stream follows (or, for `Head`, would).
    Stream,
    /// There is no such stream.
    NotFound,
    /// The stream that was asked for next is not wanted any more.
    Gone,
    /// The method is not one that the stream takes.
    NotAllowed,
}

/// One connection: reads the request, says how it is answered, and then carries the stream.
pub(crate) trait Link: Send {
    /// Reads who asks for what.
    fn request(&mut self) -> Boxed<'_, Result<Request, StreamError>>;

    /// Answers the request. For [`Reply::Stream`] this is the head that comes before the audio;
    /// `mime` is the type of the stream.
    fn reply(&mut self, reply: Reply, mime: &'static str) -> Boxed<'_, Result<(), StreamError>>;

    /// The bytes of the connection, for the stream that follows the answer.
    fn io(&mut self) -> &mut dyn Io;
}

/// Takes in the connections of one way of reaching a player.
pub(crate) trait Carrier: Send + 'static {
    /// The address that the player is told to fetch the stream from.
    fn url(&self) -> String;

    /// Waits for the next connection and says who it is from (for the log). `None` when no more
    /// can come.
    fn accept(&mut self) -> Boxed<'_, Option<(Box<dyn Link>, String)>>;
}
