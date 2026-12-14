//! The signal path: whether what the speaker plays is what the station sends.

use crate::stream::decode::SourceFormat;
use crate::stream::pcm::OutputFormat;

use super::Player;

/// What happens to the audio between the station and the speaker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignalPath {
    /// The speaker fetches the stream itself: this program does not touch it.
    Direct,
    /// The audio goes through this program and comes out with the same samples: the same rate, and
    /// at least the same bit depth.
    BitPerfect,
    /// The audio is changed on the way.
    Converted {
        /// The sample rate is not the station's.
        rate: bool,
        /// The bit depth is lower than the station's.
        depth: bool,
    },
}

/// Compares what a station sends with what is sent to the speaker. Nothing is said when the
/// station's bit depth is not known (a lossy codec does not have one), because then there is
/// nothing to be exact to.
pub(crate) fn compare(source: SourceFormat, sent: OutputFormat) -> Option<SignalPath> {
    let bits = source.bits?;
    let rate = source.rate != sent.rate;
    // a 16-bit station sent as 24-bit keeps every sample: the extra bits are zeros
    let depth = u32::from(sent.bits) < bits;
    Some(if rate || depth {
        SignalPath::Converted { rate, depth }
    } else {
        SignalPath::BitPerfect
    })
}

impl Player {
    /// The signal path of what plays now, when it is known.
    pub fn signal_path(&self) -> Option<SignalPath> {
        let playing = self.playing.as_ref().filter(|p| p.state.is_playing())?;
        match &self.stream.session {
            Some(session) => compare(self.stream.buffer.as_ref()?.source?, session.format()),
            // a station of the playlist that the speaker fetches itself
            None => playing.station_url.as_ref().map(|_| SignalPath::Direct),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(rate: u32, bits: Option<u32>) -> SourceFormat {
        SourceFormat { rate, bits }
    }

    fn sent(rate: u32, bits: u16) -> OutputFormat {
        OutputFormat { rate, bits }
    }

    #[test]
    fn the_same_rate_and_depth_is_bit_perfect() {
        assert_eq!(
            compare(source(192_000, Some(24)), sent(192_000, 24)),
            Some(SignalPath::BitPerfect)
        );
    }

    #[test]
    fn a_shallower_station_sent_deeper_keeps_its_samples() {
        assert_eq!(
            compare(source(44_100, Some(16)), sent(44_100, 24)),
            Some(SignalPath::BitPerfect)
        );
    }

    #[test]
    fn another_rate_or_less_depth_is_a_conversion() {
        assert_eq!(
            compare(source(22_050, Some(16)), sent(44_100, 16)),
            Some(SignalPath::Converted {
                rate: true,
                depth: false
            })
        );
        assert_eq!(
            compare(source(96_000, Some(24)), sent(96_000, 16)),
            Some(SignalPath::Converted {
                rate: false,
                depth: true
            })
        );
    }

    #[test]
    fn a_station_without_a_bit_depth_is_not_judged() {
        assert_eq!(compare(source(44_100, None), sent(44_100, 16)), None);
    }
}
