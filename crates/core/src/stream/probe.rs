//! Looking at a stream: what is it, and how good is it?
//!
//! [`probe`] reads the start of a stream and recognizes the container from the first bytes (the
//! `Content-Type` a server sends is often wrong). For FLAC it reads the sample rate, bit depth
//! and channels from the header, and it can measure the bitrate over a few seconds.

use std::time::Duration;

use serde::Serialize;
use tokio::time::Instant;

use super::StreamError;
use super::client::StreamClient;
use super::flac::FlacStreamInfo;
use super::ogg::PageReader;

/// How much of the start of the stream is looked at.
const HEAD_BYTES: usize = 32 * 1024;
/// The start of a measurement is not counted: servers send a burst of buffered data first.
const WARMUP: Duration = Duration::from_millis(1500);

/// What a stream is wrapped in or encoded as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Container {
    /// FLAC without a wrapper (`fLaC`).
    PlainFlac,
    /// FLAC in Ogg pages.
    OggFlac,
    /// Vorbis in Ogg pages.
    OggVorbis,
    /// Opus in Ogg pages.
    OggOpus,
    /// Something else in Ogg pages.
    OggOther,
    /// MPEG audio (MP3).
    Mp3,
    /// AAC with ADTS headers.
    Aac,
    /// A WAV stream.
    Wav,
    /// Not recognized.
    Unknown,
}

impl Container {
    /// A short name to show.
    pub fn label(self) -> &'static str {
        match self {
            Container::PlainFlac => "FLAC",
            Container::OggFlac => "Ogg FLAC",
            Container::OggVorbis => "Ogg Vorbis",
            Container::OggOpus => "Ogg Opus",
            Container::OggOther => "Ogg",
            Container::Mp3 => "MP3",
            Container::Aac => "AAC",
            Container::Wav => "WAV",
            Container::Unknown => "unknown",
        }
    }

    /// Reads a [`label`](Self::label) back.
    pub(crate) fn from_label(label: &str) -> Container {
        [
            Container::PlainFlac,
            Container::OggFlac,
            Container::OggVorbis,
            Container::OggOpus,
            Container::OggOther,
            Container::Mp3,
            Container::Aac,
            Container::Wav,
        ]
        .into_iter()
        .find(|c| c.label().eq_ignore_ascii_case(label.trim()))
        .unwrap_or(Container::Unknown)
    }

    /// The MIME types a renderer may list for this container, best first.
    pub(crate) fn mime_types(self) -> &'static [&'static str] {
        match self {
            Container::PlainFlac => &["audio/flac", "audio/x-flac"],
            Container::OggFlac => &[
                "audio/ogg",
                "application/ogg",
                "audio/x-ogg",
                "audio/x-flac+ogg",
            ],
            Container::OggVorbis => &[
                "audio/ogg",
                "application/ogg",
                "audio/x-ogg",
                "audio/vorbis",
            ],
            Container::OggOpus => &["audio/ogg", "application/ogg", "audio/opus"],
            Container::OggOther => &["audio/ogg", "application/ogg", "audio/x-ogg"],
            Container::Mp3 => &["audio/mpeg", "audio/mp3", "audio/x-mpeg"],
            Container::Aac => &[
                "audio/aac",
                "audio/aacp",
                "audio/x-aac",
                "audio/vnd.dlna.adts",
            ],
            Container::Wav => &["audio/wav", "audio/x-wav", "audio/vnd.wave"],
            Container::Unknown => &[],
        }
    }
}

/// What the start of a stream says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Detected {
    /// The container.
    pub container: Container,
    /// Samples per second, when the header says.
    pub sample_rate: Option<u32>,
    /// Number of channels, when the header says.
    pub channels: Option<u8>,
    /// Bits per sample, for FLAC.
    pub bits_per_sample: Option<u8>,
}

impl Detected {
    fn only(container: Container) -> Detected {
        Detected {
            container,
            sample_rate: None,
            channels: None,
            bits_per_sample: None,
        }
    }
}

/// Recognizes a stream from its first bytes. Pure.
pub fn detect(head: &[u8]) -> Detected {
    if head.starts_with(b"fLaC") {
        // the first metadata block is STREAMINFO: a 4-byte block header, then 34 bytes
        let info = head.get(8..42).and_then(FlacStreamInfo::parse);
        return Detected {
            container: Container::PlainFlac,
            sample_rate: info.map(|i| i.sample_rate),
            channels: info.map(|i| i.channels),
            bits_per_sample: info.map(|i| i.bits_per_sample),
        };
    }
    if head.starts_with(b"OggS") {
        return detect_ogg(head);
    }
    if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WAVE") {
        return Detected::only(Container::Wav);
    }
    if head.starts_with(b"ID3") {
        return Detected::only(Container::Mp3);
    }
    if head.len() >= 2 && head[0] == 0xFF {
        let layer = (head[1] >> 1) & 0x03;
        if head[1] & 0xF0 == 0xF0 && layer == 0 {
            return Detected::only(Container::Aac);
        }
        if head[1] & 0xE0 == 0xE0 && layer != 0 {
            return Detected::only(Container::Mp3);
        }
    }
    Detected::only(Container::Unknown)
}

fn detect_ogg(head: &[u8]) -> Detected {
    let mut reader = PageReader::new();
    reader.push(head);
    let Some(page) = reader.next_page() else {
        return Detected::only(Container::OggOther);
    };
    let packet = &page.payload;
    if packet.first() == Some(&0x7F) && packet.get(1..5) == Some(b"FLAC") {
        let info = packet.get(17..51).and_then(FlacStreamInfo::parse);
        return Detected {
            container: Container::OggFlac,
            sample_rate: info.map(|i| i.sample_rate),
            channels: info.map(|i| i.channels),
            bits_per_sample: info.map(|i| i.bits_per_sample),
        };
    }
    if packet.starts_with(b"\x01vorbis") && packet.len() >= 16 {
        return Detected {
            container: Container::OggVorbis,
            sample_rate: Some(u32::from_le_bytes([
                packet[12], packet[13], packet[14], packet[15],
            ])),
            channels: Some(packet[11]),
            bits_per_sample: None,
        };
    }
    if packet.starts_with(b"OpusHead") && packet.len() >= 10 {
        return Detected {
            container: Container::OggOpus,
            sample_rate: Some(48_000),
            channels: Some(packet[9]),
            bits_per_sample: None,
        };
    }
    Detected::only(Container::OggOther)
}

/// What [`probe`] found out about a stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StreamInfo {
    /// The URL that answered, after redirects.
    pub url: String,
    /// The container, from the data (not from the `Content-Type`).
    pub container: Container,
    /// The `Content-Type` the server sent.
    pub content_type: Option<String>,
    /// Samples per second, when known.
    pub sample_rate: Option<u32>,
    /// Number of channels, when known.
    pub channels: Option<u8>,
    /// Bits per sample, for FLAC.
    pub bits_per_sample: Option<u8>,
    /// The measured bitrate in kilobits per second, when it was measured.
    pub bitrate_kbps: Option<u32>,
    /// What the stream says about the song that plays, when it says anything. Only looked for in
    /// Ogg FLAC streams, which say it in the first bytes.
    pub track: Option<super::tags::TrackInfo>,
}

impl StreamInfo {
    /// Whether the stream names its songs: `Some(true)` when it says an artist or a title,
    /// `Some(false)` when it is a kind of stream that is looked at and says neither, and `None`
    /// when this kind of stream is not looked at (so nothing is known).
    pub fn names_songs(&self) -> Option<bool> {
        (self.container == Container::OggFlac).then(|| {
            self.track
                .as_ref()
                .is_some_and(|track| track.headline().is_some())
        })
    }
}

/// How [`probe`] works.
#[derive(Debug, Clone, Copy)]
pub struct ProbeOptions {
    /// Measure the bitrate by reading for this long in total (the first 1.5 seconds are not
    /// counted). `None` only reads the start of the stream.
    pub measure: Option<Duration>,
    /// The longest the whole probe may take.
    pub timeout: Duration,
}

impl Default for ProbeOptions {
    fn default() -> ProbeOptions {
        ProbeOptions {
            measure: None,
            timeout: Duration::from_secs(15),
        }
    }
}

/// Whether a measured bitrate can be right. Lossless audio never needs more than the raw
/// samples, so a measurement above that (5% allowed for the container) was a server sending a
/// burst, faster than real time. Without a known format anything is believed.
pub(crate) fn plausible_bitrate(
    kbps: u32,
    sample_rate: Option<u32>,
    bits: Option<u8>,
    channels: Option<u8>,
) -> bool {
    let (Some(rate), Some(bits), Some(channels)) = (sample_rate, bits, channels) else {
        return true;
    };
    let raw_kbps = u64::from(rate) * u64::from(bits) * u64::from(channels) / 1000;
    u64::from(kbps) * 100 <= raw_kbps * 105
}

/// Fetches `url` and reports what it is. The stream is closed afterwards.
pub async fn probe(
    client: &StreamClient,
    url: &str,
    options: &ProbeOptions,
) -> Result<StreamInfo, StreamError> {
    let deadline = Instant::now() + options.timeout;
    let mut response = tokio::time::timeout_at(deadline, client.get(url))
        .await
        .map_err(|_| StreamError::Timeout)??;
    let started = Instant::now();

    let mut head = Vec::new();
    while head.len() < HEAD_BYTES {
        match tokio::time::timeout_at(deadline, response.chunk()).await {
            Ok(Ok(Some(chunk))) => head.extend_from_slice(&chunk),
            Ok(Ok(None)) | Err(_) => break,
            Ok(Err(error)) => return Err(error),
        }
    }
    if head.is_empty() {
        return Err(StreamError::Protocol("the stream sent no data".into()));
    }
    let detected = detect(&head);

    let mut bitrate_kbps = None;
    if let Some(total) = options.measure {
        // count what arrives after the warm-up
        let end = (started + total).min(deadline);
        let mut counted: usize = 0;
        let mut counting_from: Option<Instant> = None;
        let mut seen = head.len();
        while Instant::now() < end {
            let Ok(Ok(Some(chunk))) = tokio::time::timeout_at(end, response.chunk()).await else {
                break;
            };
            seen += chunk.len();
            let now = Instant::now();
            if now.duration_since(started) >= WARMUP {
                if counting_from.is_none() {
                    counting_from = Some(now);
                } else {
                    counted += chunk.len();
                }
            }
        }
        let _ = seen;
        if let Some(from) = counting_from {
            let seconds = Instant::now().duration_since(from).as_secs_f64();
            if seconds >= 1.0 && counted > 0 {
                bitrate_kbps = Some((counted as f64 * 8.0 / seconds / 1000.0).round() as u32);
            }
        }
    }

    let bitrate_kbps = bitrate_kbps.filter(|&kbps| {
        plausible_bitrate(
            kbps,
            detected.sample_rate,
            detected.bits_per_sample,
            detected.channels,
        )
    });
    // an Ogg FLAC stream says what the song is before the first frame of it: the tags are in
    // the start that was read
    let track = (detected.container == Container::OggFlac)
        .then(|| {
            let mut rewrapper = super::flac::FlacRewrapper::new();
            let _ = rewrapper.push_frames(&head);
            rewrapper.announced_track().cloned()
        })
        .flatten();
    Ok(StreamInfo {
        track,
        url: response.url.to_string(),
        container: detected.container,
        content_type: response.content_type.clone(),
        sample_rate: detected.sample_rate,
        channels: detected.channels,
        bits_per_sample: detected.bits_per_sample,
        bitrate_kbps,
    })
}

#[cfg(test)]
mod tests {
    use super::super::ogg::testing::page;
    use super::*;

    fn streaminfo(rate: u32, channels: u8, bits: u8) -> Vec<u8> {
        let mut s = vec![0u8; 34];
        s[10] = (rate >> 12) as u8;
        s[11] = (rate >> 4) as u8;
        s[12] = (((rate & 0xF) as u8) << 4) | (((channels - 1) & 7) << 1) | ((bits - 1) >> 4);
        s[13] = ((bits - 1) & 0x0F) << 4;
        s
    }

    #[test]
    fn plain_flac_is_read() {
        let mut head = b"fLaC".to_vec();
        head.extend_from_slice(&[0x80, 0, 0, 34]);
        head.extend_from_slice(&streaminfo(192_000, 2, 24));
        let d = detect(&head);
        assert_eq!(d.container, Container::PlainFlac);
        assert_eq!(
            (d.sample_rate, d.channels, d.bits_per_sample),
            (Some(192_000), Some(2), Some(24))
        );
    }

    #[test]
    fn ogg_flac_vorbis_and_opus_are_told_apart() {
        let mut flac = vec![0x7F];
        flac.extend_from_slice(b"FLAC");
        flac.extend_from_slice(&[1, 0, 0, 1]);
        flac.extend_from_slice(b"fLaC");
        flac.extend_from_slice(&[0, 0, 0, 34]);
        flac.extend_from_slice(&streaminfo(96_000, 2, 24));
        let d = detect(&page(2, 1, &[&flac]));
        assert_eq!(d.container, Container::OggFlac);
        assert_eq!((d.sample_rate, d.bits_per_sample), (Some(96_000), Some(24)));

        let mut vorbis = b"\x01vorbis".to_vec();
        vorbis.extend_from_slice(&[0, 0, 0, 0, 2]);
        vorbis.extend_from_slice(&44_100u32.to_le_bytes());
        let d = detect(&page(2, 1, &[&vorbis]));
        assert_eq!(
            (d.container, d.sample_rate, d.channels),
            (Container::OggVorbis, Some(44_100), Some(2))
        );

        let mut opus = b"OpusHead".to_vec();
        opus.extend_from_slice(&[1, 2]);
        assert_eq!(detect(&page(2, 1, &[&opus])).container, Container::OggOpus);
        assert_eq!(
            detect(&page(2, 1, &[b"other"])).container,
            Container::OggOther
        );
    }

    #[test]
    fn other_containers() {
        assert_eq!(detect(b"RIFF\0\0\0\0WAVEfmt ").container, Container::Wav);
        assert_eq!(detect(b"ID3\x04\0\0").container, Container::Mp3);
        assert_eq!(detect(&[0xFF, 0xFB, 0x90, 0x00]).container, Container::Mp3);
        assert_eq!(detect(&[0xFF, 0xF1, 0x50, 0x80]).container, Container::Aac);
        assert_eq!(detect(b"<html>").container, Container::Unknown);
        assert_eq!(detect(b"").container, Container::Unknown);
    }

    #[test]
    fn a_bitrate_above_the_raw_audio_rate_is_a_burst() {
        // 16-bit/44.1 kHz stereo is 1411 kbps raw
        assert!(plausible_bitrate(900, Some(44_100), Some(16), Some(2)));
        assert!(plausible_bitrate(1411, Some(44_100), Some(16), Some(2)));
        assert!(!plausible_bitrate(4285, Some(44_100), Some(16), Some(2)));
        // nothing to compare with: believed
        assert!(plausible_bitrate(4285, None, None, None));
        assert!(plausible_bitrate(128, Some(44_100), None, Some(2)));
    }

    #[test]
    fn labels_round_trip() {
        for c in [
            Container::PlainFlac,
            Container::OggFlac,
            Container::Mp3,
            Container::Wav,
        ] {
            assert_eq!(Container::from_label(c.label()), c);
        }
        assert_eq!(Container::from_label("nonsense"), Container::Unknown);
    }

    #[test]
    fn every_known_container_has_mime_types_and_an_unknown_one_has_none() {
        for container in [
            Container::PlainFlac,
            Container::OggFlac,
            Container::OggVorbis,
            Container::OggOpus,
            Container::OggOther,
            Container::Mp3,
            Container::Aac,
            Container::Wav,
        ] {
            assert!(!container.mime_types().is_empty(), "{container:?}");
        }
        assert!(Container::Unknown.mime_types().is_empty());
        assert_eq!(Container::Unknown.label(), "unknown");
    }

    #[test]
    fn an_ogg_start_too_short_for_a_page_is_ogg_of_some_kind() {
        let d = detect(b"OggS\x00\x02");
        assert_eq!(d.container, Container::OggOther);
    }
}
