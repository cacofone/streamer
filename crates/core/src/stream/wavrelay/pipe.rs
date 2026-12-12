//! The carrier of a device of this computer: a pipe in memory, with no socket and no HTTP.
//!
//! A [`PipeHub`] belongs to one such device. The relay's end is a [`PipeCarrier`], made with
//! [`PipeHub::carrier`]; the device's end is a connection made with [`PipeHub::connect`]. Every
//! connection is a pair of `tokio::io::duplex` halves: the relay writes the WAV header and the
//! audio into its half, and the device reads them from the other. There is no head before the
//! stream and nothing is parsed: the target (`/stream.wav?start=2`) is given by whoever connects.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::io::DuplexStream;
use tokio::sync::mpsc;

use super::carrier::{Boxed, Carrier, Io, Link, Method, Reply, Request};
use crate::stream::StreamError;

/// How much a connection holds before the relay has to wait for the device: about a quarter of a
/// second of 24-bit/192 kHz audio. The relay's own buffer is what holds seconds.
const PIPE_BYTES: usize = 256 * 1024;

/// The scheme and host of the address that a device of this computer is given.
const PIPE_ORIGIN: &str = "pipe://local";

type Incoming = (Box<dyn Link>, String);

/// Where the connections of one device go: to the relay that serves it now.
#[derive(Debug, Clone, Default)]
pub struct PipeHub {
    relay: Arc<Mutex<Option<mpsc::UnboundedSender<Incoming>>>>,
}

impl std::fmt::Debug for dyn Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Link")
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl PipeHub {
    /// A hub with no relay yet.
    pub fn new() -> PipeHub {
        PipeHub::default()
    }

    /// The relay's end: connections made from now on go to it. A relay that was served by this
    /// hub before no longer gets any.
    pub(crate) fn carrier(&self) -> PipeCarrier {
        let (sender, receiver) = mpsc::unbounded_channel();
        *lock(&self.relay) = Some(sender);
        PipeCarrier { receiver }
    }

    /// The device's end of a new connection, for the stream at `target` (the path and query of
    /// the address it was given). Fails when no relay is serving this device.
    pub fn connect(&self, target: &str) -> Result<DuplexStream, StreamError> {
        let (relay_end, device_end) = tokio::io::duplex(PIPE_BYTES);
        let link: Box<dyn Link> = Box::new(PipeLink {
            io: relay_end,
            target: target.to_string(),
        });
        let sender = lock(&self.relay).clone();
        sender
            .ok_or_else(|| StreamError::Io("no stream is served to this device".into()))?
            .send((link, "pipe".to_string()))
            .map_err(|_| StreamError::Io("the stream is not served any more".into()))?;
        Ok(device_end)
    }
}

/// The relay's end of a [`PipeHub`].
pub(crate) struct PipeCarrier {
    receiver: mpsc::UnboundedReceiver<Incoming>,
}

impl Carrier for PipeCarrier {
    fn url(&self) -> String {
        format!("{}{}", PIPE_ORIGIN, super::STREAM_PATH)
    }

    fn accept(&mut self) -> Boxed<'_, Option<(Box<dyn Link>, String)>> {
        Box::pin(self.receiver.recv())
    }
}

/// One connection of a pipe: its request is the target it was made with.
struct PipeLink {
    io: DuplexStream,
    target: String,
}

impl Link for PipeLink {
    fn request(&mut self) -> Boxed<'_, Result<Request, StreamError>> {
        let request = Request {
            method: Method::Get,
            target: self.target.clone(),
            details: String::new(),
        };
        Box::pin(async move { Ok(request) })
    }

    /// Nothing comes before the stream: a refusal is an end of the pipe.
    fn reply(&mut self, _reply: Reply, _mime: &'static str) -> Boxed<'_, Result<(), StreamError>> {
        Box::pin(async { Ok(()) })
    }

    fn io(&mut self) -> &mut dyn Io {
        &mut self.io
    }
}
