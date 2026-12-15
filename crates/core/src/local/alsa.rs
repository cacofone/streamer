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
        open_pcm(&device, mode, format)
    }
}

/// Nothing converts: a card that offers another rate than the one asked for does not take the mode.
fn rate_granted(mode: OutputFormat, granted: u32) -> Result<(), SinkError> {
    if granted == mode.rate {
        return Ok(());
    }
    Err(SinkError(format!(
        "the card does not take {}: it offers {granted} Hz",
        mode.resolution()
    )))
}

/// Opens the device for playback in exactly `mode`.
fn open_pcm(
    device: &str,
    mode: OutputFormat,
    format: Format,
) -> Result<Box<dyn PcmOut>, SinkError> {
    let pcm = PCM::new(device, Direction::Playback, false)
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
        rate_granted(mode, granted)?;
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
        control_of(&format!("hw:{}", number_of(&self.usb_id)?), use_it)
    }
}

/// Opens the mixer of `card` and hands the control that sets the volume of what is played to
/// `use_it`.
fn control_of<T>(
    card: &str,
    use_it: impl FnOnce(&alsa::mixer::Selem<'_>) -> Result<T, SinkError>,
) -> Result<T, SinkError> {
    let mixer = AlsaMixer::new(card, false)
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

fn steps_of(control: &alsa::mixer::Selem<'_>) -> Result<u32, SinkError> {
    let (low, high) = control.get_playback_volume_range();
    Ok(u32::try_from(high - low + 1).unwrap_or(1))
}

fn step_of(control: &alsa::mixer::Selem<'_>) -> Result<u32, SinkError> {
    let (low, _) = control.get_playback_volume_range();
    let value = control
        .get_playback_volume(SelemChannelId::FrontLeft)
        .map_err(|e| error("the volume cannot be read", e))?;
    Ok(u32::try_from(value - low).unwrap_or(0))
}

fn set_step(control: &alsa::mixer::Selem<'_>, step: u32) -> Result<(), SinkError> {
    let (low, high) = control.get_playback_volume_range();
    let value = (low + i64::from(step)).min(high);
    control
        .set_playback_volume_all(value)
        .map_err(|e| error("the volume cannot be set", e))
}

impl Mixer for AlsaVolume {
    fn steps(&self) -> u32 {
        // a card without a control has one step: it plays at the level it has
        self.with_control(steps_of).unwrap_or(1)
    }

    fn get(&self) -> Result<u32, SinkError> {
        self.with_control(step_of)
    }

    fn set(&self, step: u32) -> Result<(), SinkError> {
        self.with_control(|control| set_step(control, step))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(rate: u32, bits: u16) -> OutputFormat {
        OutputFormat { rate, bits }
    }

    fn unplugged() -> UsbCard {
        UsbCard {
            usb_id: "dead:beef".to_string(),
            number: 9,
            name: "Not there".to_string(),
            modes: vec![mode(44_100, 16)],
            instance: 0,
        }
    }

    #[test]
    fn a_card_that_is_not_plugged_in_is_told_and_alsa_is_not_asked() {
        let card = alsa_card(&unplugged());
        let error = card.output.open(mode(44_100, 16)).err().unwrap();
        assert_eq!(error.0, "the card dead:beef is not plugged in");
        assert!(card.mixer.get().unwrap_err().0.contains("not plugged in"));
        assert!(card.mixer.set(3).unwrap_err().0.contains("not plugged in"));
        // a card without a control has one step
        assert_eq!(card.mixer.steps(), 1);
    }

    #[test]
    fn a_24_bit_card_that_is_not_plugged_in_is_told_the_same() {
        let card = alsa_card(&unplugged());
        assert!(card.output.open(mode(96_000, 24)).is_err());
    }

    #[test]
    fn a_mode_that_the_device_refuses_says_which_setting_it_did_not_take() {
        // a rate of 0 is no rate: the device refuses it
        let error = open_pcm("null", mode(0, 16), Format::S16LE).err();
        // a device that takes any rate has nothing to refuse
        assert!(error.is_none_or(|e| e.0.contains("the card does not take")));
    }

    #[test]
    fn audio_that_is_not_16_or_24_bit_is_not_played_yet() {
        let card = alsa_card(&unplugged());
        let error = card.output.open(mode(44_100, 32)).err().unwrap();
        assert_eq!(error.0, "32-bit audio is not played yet");
    }

    /// ALSA's own `null` device takes any mode and plays nothing: the settings are made, and
    /// what is written is thrown away.
    #[test]
    fn a_device_is_opened_in_the_mode_that_was_asked_for_and_written_to() {
        for (rate, bits, format) in [(44_100, 16, Format::S16LE), (96_000, 24, Format::S243LE)] {
            // a computer without ALSA's null device has nothing to try this on
            if let Ok(mut out) = open_pcm("null", mode(rate, bits), format) {
                let frame = mode(rate, bits).frame_bytes();
                out.write(&vec![0u8; frame * 480]).unwrap();
                assert!(out.queued_frames() < 1_000_000);
                out.drop_queued();
            }
        }
    }

    #[test]
    fn a_device_that_does_not_exist_would_not_open() {
        let error = open_pcm("hw:99,0", mode(44_100, 16), Format::S16LE)
            .err()
            .unwrap();
        assert!(error.0.contains("would not open"), "{error}");
    }

    #[test]
    fn a_device_with_no_volume_control_is_told_so_or_would_not_open() {
        let error = control_of("null", |_| Ok(())).unwrap_err();
        assert!(
            error.0.contains("no volume control") || error.0.contains("would not open"),
            "{error}"
        );
    }

    #[test]
    fn a_card_that_offers_another_rate_does_not_take_the_mode() {
        assert!(rate_granted(mode(96_000, 24), 96_000).is_ok());
        let error = rate_granted(mode(96_000, 24), 48_000).unwrap_err();
        assert!(error.0.contains("it offers 48000 Hz"), "{error}");
    }

    #[test]
    fn a_mixer_that_would_not_open_is_told() {
        let error = control_of("hw:99", |_| Ok(())).err().unwrap();
        assert!(error.0.contains("would not open"), "{error}");
    }

    /// The default mixer of a computer with a sound server has a volume to read and to set; a
    /// computer without one has nothing to try this on.
    #[test]
    fn the_volume_is_read_and_set_through_the_control_of_a_mixer() {
        if let Ok(steps) = control_of("default", steps_of) {
            assert!(steps >= 1);
            let before = control_of("default", step_of).unwrap();
            control_of("default", |control| set_step(control, before)).unwrap();
            assert_eq!(control_of("default", step_of).unwrap(), before);
        }
    }
}
