//! A USB sound card played through ALSA, straight to the hardware (`hw:`): nothing converts,
//! so a mode that the card does not have is refused and not changed silently.

use alsa::mixer::{Mixer as AlsaMixer, SelemChannelId, SelemId};
use alsa::pcm::{Access, Format, HwParams, PCM};
use alsa::{Direction, ValueOr};

use super::output::{Card, Mixer, Output, PcmOut, SinkError};
use super::{ProcAsound, UsbCard, usb_cards};
use crate::stream::pcm::OutputFormat;
use std::sync::Arc;

/// The volume controls that are tried, in this order: the card's own control of what it plays.
const CONTROLS: [&str; 4] = ["PCM", "Master", "Headphone", "Speaker"];

/// How much audio the card is asked to hold: it takes less when its driver limits the buffer.
const BUFFER_SECONDS: f64 = 0.5;

fn error(what: &str, cause: impl std::fmt::Display) -> SinkError {
    SinkError(format!("{what}: {cause}"))
}

/// The number the card has now, found by its USB id: the number changes when the card is plugged
/// in again, and asking ALSA for a card that is gone only fills the terminal with errors. A card
/// that is not there is told here, and ALSA is not asked.
fn number_of(usb_id: &str) -> Result<u32, SinkError> {
    usb_cards(&ProcAsound::new())
        .into_iter()
        .find(|card| card.usb_id == usb_id)
        .map(|card| card.number)
        .ok_or_else(|| SinkError(format!("the card {usb_id} is not plugged in")))
}

/// A card, found by its USB id each time it is opened, for playback.
#[derive(Debug, Clone)]
pub(super) struct AlsaOutput {
    usb_id: String,
}

impl Output for AlsaOutput {
    fn open(&self, mode: OutputFormat) -> Result<Box<dyn PcmOut>, SinkError> {
        let format = match mode.bits {
            16 => Format::S16LE,
            24 => Format::S243LE,
            bits => return Err(SinkError(format!("{bits}-bit audio is not played yet"))),
        };
        let device = format!("hw:{},0", number_of(&self.usb_id)?);
        let pcm = PCM::new(&device, Direction::Playback, false)
            .map_err(|e| error(&format!("the card {device} would not open"), e))?;
        {
            let hw = HwParams::any(&pcm).map_err(|e| error("the card gave no modes", e))?;
            let refused = |what: &str| {
                let what = what.to_string();
                move |e: alsa::Error| {
                    error(
                        &format!("the card does not take {} ({what})", mode.resolution()),
                        e,
                    )
                }
            };
            hw.set_access(Access::RWInterleaved)
                .map_err(refused("access"))?;
            hw.set_channels(2).map_err(refused("two channels"))?;
            hw.set_format(format).map_err(refused("format"))?;
            hw.set_rate_resample(false).map_err(refused("resampling"))?;
            hw.set_rate(mode.rate, ValueOr::Nearest)
                .map_err(refused("rate"))?;
            let granted = hw.get_rate().map_err(refused("rate"))?;
            if granted != mode.rate {
                return Err(SinkError(format!(
                    "the card does not take {}: it offers {granted} Hz",
                    mode.resolution()
                )));
            }
            // the driver may limit the buffer by bytes: ask, and keep what was granted
            let wanted = (f64::from(mode.rate) * BUFFER_SECONDS) as alsa::pcm::Frames;
            let buffer = hw.set_buffer_size_near(wanted).map_err(refused("buffer"))?;
            hw.set_period_size_near(buffer / 4, ValueOr::Nearest)
                .map_err(refused("period"))?;
            pcm.hw_params(&hw).map_err(refused("settings"))?;
        }
        Ok(Box::new(AlsaPcm {
            pcm,
            frame: mode.frame_bytes(),
            underruns: 0,
        }))
    }
}

struct AlsaPcm {
    pcm: PCM,
    frame: usize,
    underruns: u64,
}

impl PcmOut for AlsaPcm {
    fn write(&mut self, bytes: &[u8]) -> Result<(), SinkError> {
        let io = self.pcm.io_bytes();
        let mut done = 0;
        while done < bytes.len() {
            match io.writei(&bytes[done..]) {
                Ok(frames) => done += frames * self.frame,
                Err(failure) => {
                    // an underrun (the card ran dry) or a suspend: start the card again and go on
                    self.underruns += 1;
                    tracing::debug!(underruns = self.underruns, %failure, "local: the card ran dry");
                    self.pcm
                        .recover(failure.errno(), true)
                        .map_err(|e| error("the card cannot go on", e))?;
                }
            }
        }
        Ok(())
    }

    fn drop_queued(&mut self) {
        let _ = self.pcm.drop();
    }

    fn queued_frames(&mut self) -> u64 {
        self.pcm
            .delay()
            .map_or(0, |frames| u64::try_from(frames).unwrap_or(0))
    }
}

/// The volume control of card `number`: hardware volume, which leaves the samples alone.
#[derive(Debug, Clone)]
pub(super) struct AlsaVolume {
    usb_id: String,
}

impl AlsaVolume {
    /// Opens the mixer and finds the control that sets the volume of what is played.
    fn with_control<T>(
        &self,
        use_it: impl FnOnce(&alsa::mixer::Selem<'_>) -> Result<T, SinkError>,
    ) -> Result<T, SinkError> {
        let card = format!("hw:{}", number_of(&self.usb_id)?);
        let mixer = AlsaMixer::new(&card, false)
            .map_err(|e| error(&format!("the mixer of {card} would not open"), e))?;
        for name in CONTROLS {
            if let Some(control) = mixer.find_selem(&SelemId::new(name, 0))
                && control.has_playback_volume()
            {
                return use_it(&control);
            }
        }
        Err(SinkError("the card has no volume control".into()))
    }
}

impl Mixer for AlsaVolume {
    fn steps(&self) -> u32 {
        // a card without a control has one step: it plays at the level it has
        self.with_control(|control| {
            let (low, high) = control.get_playback_volume_range();
            Ok(u32::try_from(high - low + 1).unwrap_or(1))
        })
        .unwrap_or(1)
    }

    fn get(&self) -> Result<u32, SinkError> {
        self.with_control(|control| {
            let (low, _) = control.get_playback_volume_range();
            let value = control
                .get_playback_volume(SelemChannelId::FrontLeft)
                .map_err(|e| error("the volume cannot be read", e))?;
            Ok(u32::try_from(value - low).unwrap_or(0))
        })
    }

    fn set(&self, step: u32) -> Result<(), SinkError> {
        self.with_control(|control| {
            let (low, high) = control.get_playback_volume_range();
            let value = (low + i64::from(step)).min(high);
            control
                .set_playback_volume_all(value)
                .map_err(|e| error("the volume cannot be set", e))
        })
    }
}

/// The card, as the handler uses it: found again by its USB id whenever it is opened.
pub fn alsa_card(card: &UsbCard) -> Card {
    Card {
        output: Arc::new(AlsaOutput {
            usb_id: card.usb_id.clone(),
        }),
        mixer: Arc::new(AlsaVolume {
            usb_id: card.usb_id.clone(),
        }),
    }
}
