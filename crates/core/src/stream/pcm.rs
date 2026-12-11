//! The one format every renderer is sent: PCM in a RIFF/WAV container.
//!
//! A stream that never ends has no length, so the header says the data is as long as it can be
//! (`0xFFFFFFFF`) and the samples follow for as long as the connection stays open.

use std::time::Duration;

/// The channels of the output: stereo, always.
pub(crate) const CHANNELS: u16 = 2;

/// The sample rate and bit depth of what is sent to a renderer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OutputFormat {
    /// Samples per second, per channel.
    pub rate: u32,
    /// Bits per sample: 16 or 24.
    pub bits: u16,
}

/// A sample rate in kilohertz, as a person writes it: `44100` is `44.1`, `96000` is `96`.
pub(crate) fn khz(hz: u32) -> String {
    let text = format!("{:.2}", f64::from(hz) / 1000.0);
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The resolution as it is shown on screen, with a space round the slash: `24-bit / 192 kHz`.
/// ([`OutputFormat::resolution`] is the form the playlist keeps.)
impl std::fmt::Display for OutputFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}-bit / {} kHz", self.bits, khz(self.rate))
    }
}

impl OutputFormat {
    /// 24-bit/192 kHz: what hi-res renderers take, and where every renderer starts.
    pub const HI_RES: OutputFormat = OutputFormat {
        rate: 192_000,
        bits: 24,
    };

    /// The formats a renderer can be limited to, best first. The best is no limit at all.
    pub fn ladder() -> &'static [OutputFormat] {
        &OutputFormat::LADDER
    }

    /// The formats to step down through, best first, for a renderer that cannot take the one
    /// before.
    /// The format every renderer takes: 16-bit/44.1 kHz.
    pub(crate) const SAFE: OutputFormat = OutputFormat::LADDER[4];

    pub(crate) const LADDER: [OutputFormat; 5] = [
        OutputFormat {
            rate: 192_000,
            bits: 24,
        },
        OutputFormat {
            rate: 96_000,
            bits: 24,
        },
        OutputFormat {
            rate: 48_000,
            bits: 24,
        },
        OutputFormat {
            rate: 48_000,
            bits: 16,
        },
        OutputFormat {
            rate: 44_100,
            bits: 16,
        },
    ];

    /// The format a station is sent in, when it is sent as it is: its own sample rate and depth,
    /// as far as a renderer takes them. A rate that renderers do not play (22.05 or 32 kHz, say)
    /// goes up to the next one that they do; what is above `max` comes down to it. A depth above
    /// 16 bits is 24; a station that is not lossless is 16.
    pub(crate) fn native(rate: u32, bits: Option<u32>, max: OutputFormat) -> OutputFormat {
        const RATES: [u32; 6] = [44_100, 48_000, 88_200, 96_000, 176_400, 192_000];
        let standard = RATES
            .iter()
            .copied()
            .find(|r| *r >= rate)
            .unwrap_or(RATES[RATES.len() - 1]);
        let bits = if bits.is_some_and(|b| b > 16) { 24 } else { 16 };
        OutputFormat {
            rate: standard.min(max.rate),
            bits: bits.min(max.bits),
        }
    }

    /// The bytes of one sample.
    pub(crate) fn sample_bytes(self) -> usize {
        usize::from(self.bits) / 8
    }

    /// The bytes of one frame: one sample for each channel.
    pub(crate) fn frame_bytes(self) -> usize {
        self.sample_bytes() * usize::from(CHANNELS)
    }

    /// The bytes that play for one second.
    pub(crate) fn bytes_per_second(self) -> usize {
        self.frame_bytes() * self.rate as usize
    }

    /// How long this many bytes play.
    #[cfg(test)]
    pub(crate) fn duration_of(self, bytes: usize) -> Duration {
        Duration::from_secs_f64(bytes as f64 / self.bytes_per_second() as f64)
    }

    /// How many bytes are needed for this much audio, a whole number of frames.
    pub(crate) fn bytes_for(self, duration: Duration) -> usize {
        (duration.as_secs_f64() * f64::from(self.rate)) as usize * self.frame_bytes()
    }

    /// The name shown on screen, such as `WAV 24/192` or `WAV 16/44.1`.
    pub fn label(self) -> String {
        format!("WAV {}/{}", self.bits, khz(self.rate))
    }

    /// The resolution as the playlist writes it: `24-bit/192 kHz`, `16-bit/44.1 kHz`.
    pub fn resolution(self) -> String {
        format!("{}-bit/{} kHz", self.bits, khz(self.rate))
    }

    /// How a renderer names it, such as `PCM 24-bit/48 kHz` or `PCM 16-bit/44.1 kHz`.
    pub fn pcm_label(self) -> String {
        format!("PCM {}", self.resolution())
    }

    /// How much data this is every second, in kilobits (1000 bits): `9216` for 24-bit/192 kHz.
    pub fn kbps(self) -> usize {
        self.bytes_per_second() * 8 / 1000
    }

    /// The header of a WAV stream that never ends: the sizes are the largest a header can say.
    pub(crate) fn wav_header(self) -> Vec<u8> {
        let frame = u16::try_from(self.frame_bytes()).unwrap_or(u16::MAX);
        let mut header = Vec::with_capacity(44);
        header.extend_from_slice(b"RIFF");
        header.extend_from_slice(&u32::MAX.to_le_bytes());
        header.extend_from_slice(b"WAVE");
        header.extend_from_slice(b"fmt ");
        header.extend_from_slice(&16u32.to_le_bytes());
        header.extend_from_slice(&1u16.to_le_bytes()); // PCM
        header.extend_from_slice(&CHANNELS.to_le_bytes());
        header.extend_from_slice(&self.rate.to_le_bytes());
        header.extend_from_slice(&(self.bytes_per_second() as u32).to_le_bytes());
        header.extend_from_slice(&frame.to_le_bytes());
        header.extend_from_slice(&self.bits.to_le_bytes());
        header.extend_from_slice(b"data");
        header.extend_from_slice(&u32::MAX.to_le_bytes());
        header
    }

    /// Writes interleaved samples (`-1.0..=1.0`) as little-endian integers.
    pub(crate) fn encode(self, samples: &[f32], out: &mut Vec<u8>) {
        match self.bits {
            16 => {
                for sample in samples {
                    let value = (sample * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16;
                    out.extend_from_slice(&value.to_le_bytes());
                }
            }
            _ => {
                for sample in samples {
                    let value = (sample * 8_388_608.0)
                        .round()
                        .clamp(-8_388_608.0, 8_388_607.0) as i32;
                    out.extend_from_slice(&value.to_le_bytes()[..3]);
                }
            }
        }
    }

    /// Silence of this length.
    pub fn silence(self, duration: Duration) -> Vec<u8> {
        vec![0; self.bytes_for(duration)]
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn rates_are_written_like_in_the_playlist() {
        assert_eq!(khz(44_100), "44.1");
        assert_eq!(khz(48_000), "48");
        assert_eq!(khz(96_000), "96");
        assert_eq!(khz(192_000), "192");
        assert_eq!(khz(176_400), "176.4");
        assert_eq!(khz(22_050), "22.05");
    }

    #[test]
    fn a_resolution_has_one_text_for_the_playlist_and_one_for_the_screen() {
        let cd = OutputFormat::LADDER[4];
        assert_eq!(cd.resolution(), "16-bit/44.1 kHz");
        assert_eq!(cd.to_string(), "16-bit / 44.1 kHz");
        assert_eq!(OutputFormat::HI_RES.resolution(), "24-bit/192 kHz");
        assert_eq!(OutputFormat::HI_RES.to_string(), "24-bit / 192 kHz");
        // what a station says about itself is the same text as what is measured
        assert_eq!(
            OutputFormat::LADDER[1].pcm_label(),
            format!("PCM {}", OutputFormat::LADDER[1].resolution())
        );
    }

    use super::*;

    #[test]
    fn the_header_of_an_endless_stream_has_the_largest_sizes() {
        let header = OutputFormat::HI_RES.wav_header();
        assert_eq!(header.len(), 44);
        assert_eq!(&header[0..4], b"RIFF");
        assert_eq!(&header[4..8], &u32::MAX.to_le_bytes());
        assert_eq!(&header[40..44], &u32::MAX.to_le_bytes());
        assert_eq!(
            u32::from_le_bytes(header[24..28].try_into().unwrap()),
            192_000
        );
        assert_eq!(
            u32::from_le_bytes(header[28..32].try_into().unwrap()),
            1_152_000
        );
        assert_eq!(u16::from_le_bytes(header[32..34].try_into().unwrap()), 6);
        assert_eq!(u16::from_le_bytes(header[34..36].try_into().unwrap()), 24);
    }

    #[test]
    fn what_is_sent_is_named_by_its_depth_and_rate() {
        assert_eq!(OutputFormat::HI_RES.label(), "WAV 24/192");
        assert_eq!(OutputFormat::LADDER[4].label(), "WAV 16/44.1");
        assert_eq!(OutputFormat::HI_RES.pcm_label(), "PCM 24-bit/192 kHz");
        assert_eq!(OutputFormat::HI_RES.kbps(), 9216);
        assert_eq!(OutputFormat::LADDER[4].kbps(), 1411);
        assert_eq!(OutputFormat::LADDER[4].pcm_label(), "PCM 16-bit/44.1 kHz");
    }

    #[test]
    fn samples_are_written_as_little_endian_integers() {
        let mut out = Vec::new();
        OutputFormat::HI_RES.encode(&[0.0, 0.5, -0.5, 1.0, -1.0], &mut out);
        assert_eq!(
            out,
            [
                0, 0, 0, // 0.0
                0, 0, 0x40, // 0.5
                0, 0, 0xC0, // -0.5
                0xFF, 0xFF, 0x7F, // 1.0 clips to the largest
                0, 0, 0x80, // -1.0
            ]
        );
        let mut out = Vec::new();
        OutputFormat::LADDER[4].encode(&[0.5, -0.5], &mut out);
        assert_eq!(out, [0, 0x40, 0, 0xC0]);
    }

    #[test]
    fn a_24_bit_sample_that_came_from_24_bits_is_written_as_it_was() {
        // f32 holds 24 bits exactly, so a stream that is not resampled stays bit-perfect
        for value in [-8_388_608i32, -1, 0, 1, 123_456, 8_388_607] {
            let mut out = Vec::new();
            OutputFormat::HI_RES.encode(&[value as f32 / 8_388_608.0], &mut out);
            let back = i32::from_le_bytes([
                out[0],
                out[1],
                out[2],
                if out[2] & 0x80 != 0 { 0xFF } else { 0 },
            ]);
            assert_eq!(back, value);
        }
    }

    #[test]
    fn a_station_is_sent_in_its_own_format_as_far_as_the_renderer_takes_it() {
        let max = OutputFormat::HI_RES;
        let native = |rate, bits| OutputFormat::native(rate, bits, max);
        assert_eq!(native(44_100, Some(16)).label(), "WAV 16/44.1");
        assert_eq!(native(48_000, Some(24)).label(), "WAV 24/48");
        assert_eq!(native(192_000, Some(24)).label(), "WAV 24/192");
        // not lossless: 16 bits
        assert_eq!(native(44_100, None).label(), "WAV 16/44.1");
        // a rate renderers do not play goes up to the next one
        assert_eq!(native(22_050, None).rate, 44_100);
        assert_eq!(native(32_000, Some(16)).rate, 44_100);
        assert_eq!(native(88_200, Some(16)).rate, 88_200);
        // and what the renderer cannot take comes down
        assert_eq!(native(384_000, Some(32)).label(), "WAV 24/192");
        let small = OutputFormat {
            rate: 96_000,
            bits: 16,
        };
        assert_eq!(
            OutputFormat::native(192_000, Some(24), small).label(),
            "WAV 16/96"
        );
    }

    #[test]
    fn the_size_of_a_second_follows_from_the_format() {
        assert_eq!(OutputFormat::HI_RES.bytes_per_second(), 1_152_000);
        assert_eq!(
            OutputFormat::HI_RES.duration_of(2_304_000),
            Duration::from_secs(2)
        );
        assert_eq!(
            OutputFormat::HI_RES.bytes_for(Duration::from_millis(100)) % 6,
            0
        );
    }
}
