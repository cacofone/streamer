//! The sound cards of the computer that runs the program, as playback devices.
//!
//! A card is found by [`usb_cards`], from what a [`CardSource`] tells about the cards of the
//! computer: Linux reads `/proc/asound` (see `proc`), and another system can give its own. A card
//! is identified by its USB id, never by its number or its name, which both change when the
//! device is plugged in again.
//!
//! What a card takes is read from the modes it declares ([`probe::parse_stream0`]): the exact
//! rates at 16 and at 24 bits, which is what `OutputFormat::native_in` needs.

use crate::stream::pcm::OutputFormat;

#[cfg(target_os = "linux")]
mod alsa;
mod handler;
pub mod output;
pub mod probe;
#[cfg(target_os = "linux")]
mod proc;
mod sink;
mod volume;

#[cfg(target_os = "linux")]
pub use alsa::alsa_card;
pub use handler::LocalHandler;
pub use output::{Card, Mixer, Output, PcmOut, SinkError};
#[cfg(target_os = "linux")]
pub use proc::ProcAsound;

/// What a card says about itself, as text, before anything is read from it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RawCard {
    /// The number of the card now. It changes.
    pub number: u32,
    /// The id, such as `USB` or `USB_1`. It is not unique and it changes.
    pub id: String,
    /// The name of the card, from the list of cards.
    pub name: String,
    /// The USB vendor and product, `19b5:0041`; `None` for a card that is not on USB.
    pub usb_id: Option<String>,
    /// Where the device is on the USB bus, `001/005`.
    pub usb_bus: Option<String>,
    /// The text of the card's list of stream formats (`stream0`), when it has one.
    pub streams: Option<String>,
}

/// Lists the cards of the computer.
pub trait CardSource {
    /// All the cards, whatever they are.
    fn cards(&self) -> Vec<RawCard>;
}

/// A USB sound card that can play stereo, with what it takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbCard {
    /// The USB vendor and product: what identifies the device.
    pub usb_id: String,
    /// The number of the card now; for opening it, never for finding it again.
    pub number: u32,
    /// The name to show.
    pub name: String,
    /// The exact stereo modes it opens, at 16 and 24 bits, best first.
    pub modes: Vec<OutputFormat>,
    /// Which of several cards with the same USB id this is (0 for the first).
    pub instance: usize,
}

impl UsbCard {
    /// The identity of the device as a renderer's uuid, `local-19b5-0041`. A second card with
    /// the same USB id is told apart by a number at the end.
    pub fn uuid(&self) -> String {
        let base = format!("local-{}", self.usb_id.replace(':', "-"));
        if self.instance == 0 {
            base
        } else {
            format!("{base}-{}", self.instance + 1)
        }
    }

    /// Where the device is found again after a restart: `local:19b5:0041`.
    pub fn location(&self) -> String {
        format!("local:{}", self.usb_id)
    }
}

/// The USB cards of `source` that play stereo, in the order of their numbers. A card that is not
/// on USB (the computer's own output, HDMI) is not listed, nor a card with no stereo playback
/// mode at 16 or 24 bits.
pub fn usb_cards(source: &dyn CardSource) -> Vec<UsbCard> {
    let mut raw = source.cards();
    raw.sort_by_key(|card| card.number);
    let mut found: Vec<UsbCard> = Vec::new();
    for card in raw {
        let (Some(usb_id), Some(streams)) = (card.usb_id.clone(), card.streams.as_deref()) else {
            continue;
        };
        let modes = probe::parse_stream0(streams);
        if modes.is_empty() {
            continue;
        }
        let instance = found.iter().filter(|c| c.usb_id == usb_id).count();
        let name = if card.name.is_empty() {
            card.id.clone()
        } else {
            card.name.clone()
        };
        found.push(UsbCard {
            usb_id,
            number: card.number,
            name,
            modes,
            instance,
        });
    }
    found
}

#[cfg(test)]
mod tests;
