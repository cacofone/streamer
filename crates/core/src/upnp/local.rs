//! A device that answers in the same process: the actions of a renderer without the network.
//!
//! Every control call goes through one function, `Soap::action`. For a speaker it sends SOAP
//! over HTTP. For a device of this computer (a USB sound card, say) the same call is handed to a
//! [`LocalControl`], which answers with the XML a speaker would send. Nothing above that
//! function knows the difference.

use std::fmt::Debug;
use std::future::Future;
use std::pin::Pin;

use super::control::ControlError;

/// The answer to one action: the XML of the reply, or why it was refused.
pub type LocalAnswer<'a> = Pin<Box<dyn Future<Output = Result<Vec<u8>, ControlError>> + Send + 'a>>;

/// Answers the actions of `AVTransport`, `RenderingControl` and `ConnectionManager` for a
/// device in this process. The answers are small XML strings, read with the same code that
/// reads a speaker's.
pub trait LocalControl: Debug + Send + Sync {
    /// Does the action `name` with `arguments` (the XML inside the action element) and answers
    /// like a renderer would: the body of the reply, or a [`ControlError::Fault`] for a refusal.
    fn action<'a>(&'a self, name: &'a str, arguments: &'a str) -> LocalAnswer<'a>;
}
