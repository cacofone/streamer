//! What a sound card is to the program: something that takes samples, and a volume.
//!
//! The sink and the handler are written against these two traits. ALSA on Linux is one way to
//! fill them in (see `alsa`); a callback that an Android player pulls from is another. Tests use a
//! device that only keeps what it is given.

use std::sync::Arc;

use crate::stream::pcm::OutputFormat;

/// Why a card could not be opened or written to.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct SinkError(pub String);

/// A card that is open, in one mode.
pub trait PcmOut: Send {
    /// Plays these interleaved little-endian samples (a whole number of frames). Waits until the
    /// card has taken all of them: this is where the program is paced by the card's own clock.
    fn write(&mut self, bytes: &[u8]) -> Result<(), SinkError>;

    /// Throws away what the card has been given and has not played.
    fn drop_queued(&mut self);

    /// How many frames the card holds that have not been played yet.
    fn queued_frames(&mut self) -> u64;
}

/// Opens a card in one of its modes.
pub trait Output: Send + Sync {
    /// Opens the card for stereo playback in exactly `mode` (no conversion by the system), and
    /// says what it was given: it may be a mode that carries what was asked, see `carrier`.
    fn open(&self, mode: OutputFormat) -> Result<Box<dyn PcmOut>, SinkError>;
}

/// The volume control of a card, in the steps that it has.
pub trait Mixer: Send + Sync {
    /// How many steps the control has, the lowest (silent or not) being 0.
    fn steps(&self) -> u32;

    /// The step now.
    fn get(&self) -> Result<u32, SinkError>;

    /// Moves the control to a step.
    fn set(&self, step: u32) -> Result<(), SinkError>;
}

/// A card as the handler uses it.
#[derive(Clone)]
pub struct Card {
    /// Opens it.
    pub output: Arc<dyn Output>,
    /// Its volume control.
    pub mixer: Arc<dyn Mixer>,
}

impl std::fmt::Debug for Card {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Card")
    }
}
