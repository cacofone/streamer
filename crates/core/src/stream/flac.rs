//! Turning an Ogg FLAC stream into a plain FLAC stream.
//!
//! Ogg FLAC wraps FLAC frames in Ogg pages. A plain ("native") FLAC stream is the same frames
//! after a short header. [`FlacRewrapper`] unpacks the frames and writes the plain header in
//! front of them, so the audio data is passed on bit for bit: nothing is decoded or encoded.
//!
//! Live Ogg streams start a new logical stream at every track change (a new header, with the
//! same audio format). The rewrapper writes the plain header once and skips the new ones.

use super::StreamError;
use super::ogg::{PacketReader, Page, PageReader};
use super::tags::{TrackInfo, parse_vorbis_comment};

/// The data a FLAC `STREAMINFO` block carries about the audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlacStreamInfo {
    /// Samples per second.
    pub sample_rate: u32,
    /// Number of channels.
    pub channels: u8,
    /// Bits per sample.
    pub bits_per_sample: u8,
}

impl FlacStreamInfo {
    /// Reads a 34-byte `STREAMINFO` block body.
    pub fn parse(block: &[u8]) -> Option<FlacStreamInfo> {
        if block.len() < 18 {
            return None;
        }
        // after 2+2 bytes of block sizes and 3+3 of frame sizes: 20 bits of sample rate,
        // 3 bits of channels minus one, 5 bits of bits per sample minus one
        let sample_rate = (u32::from(block[10]) << 12)
            | (u32::from(block[11]) << 4)
            | (u32::from(block[12]) >> 4);
        let channels = ((block[12] >> 1) & 0x07) + 1;
        let bits = (((block[12] & 1) << 4) | (block[13] >> 4)) + 1;
        (sample_rate > 0).then_some(FlacStreamInfo {
            sample_rate,
            channels,
            bits_per_sample: bits,
        })
    }
}

/// A piece of the plain FLAC stream: the header, or one audio frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// The bytes.
    pub bytes: Vec<u8>,
    /// How many samples (per channel) of audio the bytes hold; 0 for the header.
    pub samples: u32,
    /// The song that starts with this frame, when the stream says a new one begins here. The
    /// station sends what it says about a song just before the song, and this is the frame that
    /// the song starts with, so a display can change when the song is heard.
    pub track: Option<TrackInfo>,
}

/// How many samples a FLAC frame holds, from its header. `None` if the header is not valid.
pub fn frame_samples(frame: &[u8]) -> Option<u32> {
    if frame.len() < 5 || frame[0] != 0xFF || frame[1] & 0xFC != 0xF8 {
        return None;
    }
    let code = frame[2] >> 4;
    match code {
        1 => Some(192),
        2..=5 => Some(576 << (code - 2)),
        8..=15 => Some(256 << (code - 8)),
        6 | 7 => {
            // the frame number follows, in a UTF-8 style code of one to seven bytes
            let first = frame[4];
            let extra = match first {
                0x00..=0x7F => 0,
                0xC0..=0xDF => 1,
                0xE0..=0xEF => 2,
                0xF0..=0xF7 => 3,
                0xF8..=0xFB => 4,
                0xFC..=0xFD => 5,
                0xFE => 6,
                _ => return None,
            };
            let at = 5 + extra;
            if code == 6 {
                Some(u32::from(*frame.get(at)?) + 1)
            } else {
                Some(u32::from(u16::from_be_bytes([*frame.get(at)?, *frame.get(at + 1)?])) + 1)
            }
        }
        _ => None,
    }
}

/// Where the parts of a FLAC frame header are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FrameHeader {
    /// The frame number (fixed block size) or the number of the first sample (variable).
    number: u64,
    /// How many bytes the number takes.
    number_len: usize,
    /// Whether the block size is variable, which makes the number a sample number.
    variable: bool,
    /// The length of the header with its checksum.
    len: usize,
}

/// Reads the header of a FLAC frame. `None` if it is not one, or is cut short.
fn parse_frame_header(frame: &[u8]) -> Option<FrameHeader> {
    if frame.len() < 6 || frame[0] != 0xFF || frame[1] & 0xFC != 0xF8 {
        return None;
    }
    let first = frame[4];
    let number_len = match first {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        0xF8..=0xFB => 5,
        0xFC..=0xFD => 6,
        0xFE => 7,
        _ => return None,
    };
    let mut number = if number_len == 1 {
        u64::from(first)
    } else {
        u64::from(first & (0x7F >> number_len))
    };
    for byte in frame.get(5..4 + number_len)? {
        if byte & 0xC0 != 0x80 {
            return None;
        }
        number = (number << 6) | u64::from(byte & 0x3F);
    }
    let block_extra = match frame[2] >> 4 {
        6 => 1,
        7 => 2,
        _ => 0,
    };
    let rate_extra = match frame[2] & 0x0F {
        12 => 1,
        13 | 14 => 2,
        _ => 0,
    };
    let len = 4 + number_len + block_extra + rate_extra + 1;
    (frame.len() >= len + 2).then_some(FrameHeader {
        number,
        number_len,
        variable: frame[1] & 1 == 1,
        len,
    })
}

/// A frame number in the UTF-8 style code of FLAC.
fn encode_frame_number(number: u64) -> Vec<u8> {
    let len = match number {
        0..=0x7F => return vec![number as u8],
        0x80..=0x7FF => 2,
        0x800..=0xFFFF => 3,
        0x1_0000..=0x1F_FFFF => 4,
        0x20_0000..=0x3FF_FFFF => 5,
        0x400_0000..=0x7FFF_FFFF => 6,
        _ => 7,
    };
    let mut bytes = vec![(0xFFu16 << (8 - len)) as u8 | (number >> (6 * (len - 1))) as u8];
    for i in (0..len - 1).rev() {
        bytes.push(0x80 | ((number >> (6 * i)) & 0x3F) as u8);
    }
    bytes
}

/// The CRC-8 that ends a frame header (polynomial 0x07).
fn crc8(data: &[u8]) -> u8 {
    data.iter().fold(0u8, |mut crc, byte| {
        crc ^= byte;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 {
                (crc << 1) ^ 0x07
            } else {
                crc << 1
            };
        }
        crc
    })
}

/// The CRC-16 that ends a frame (polynomial 0x8005).
fn crc16(data: &[u8]) -> u16 {
    data.iter().fold(0u16, |mut crc, byte| {
        crc ^= u16::from(*byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x8005
            } else {
                crc << 1
            };
        }
        crc
    })
}

/// The same frame with another number: the header and the checksums are written again.
fn with_frame_number(frame: &[u8], header: FrameHeader, number: u64) -> Vec<u8> {
    let mut out = frame[..4].to_vec();
    out.extend(encode_frame_number(number));
    out.extend_from_slice(&frame[4 + header.number_len..header.len - 1]);
    out.push(crc8(&out));
    out.extend_from_slice(&frame[header.len..frame.len() - 2]);
    let crc = crc16(&out);
    out.extend_from_slice(&crc.to_be_bytes());
    out
}

/// How the frames of the logical stream being read are numbered in the output.
#[derive(Debug, Clone, Copy)]
struct Numbering {
    /// The number the first frame of this logical stream has in the input.
    from: u64,
    /// The number it has in the output.
    to: u64,
}

/// The most data collected for one packet; a FLAC frame is far smaller.
const MAX_PACKET: usize = 4 * 1024 * 1024;
/// How much data may arrive before a FLAC header is found.
const MAX_BEFORE_HEADER: usize = 512 * 1024;

/// Converts Ogg FLAC bytes to plain FLAC bytes, piece by piece.
#[derive(Debug, Default)]
pub struct FlacRewrapper {
    pages: PageReader,
    packets: PacketReader,
    /// The logical stream being followed.
    serial: Option<u32>,
    info: Option<FlacStreamInfo>,
    header_written: bool,
    /// Set when a later logical stream has another audio format than the first.
    format_changed: bool,
    received: usize,
    /// What the stream said about the song that comes next, until its first frame goes out.
    pending_track: Option<TrackInfo>,
    /// The song that the stream announced last, whether or not its first frame has come.
    last_track: Option<TrackInfo>,
    /// How the logical stream being read is numbered in the output; set by its first frame.
    numbering: Option<Numbering>,
    /// The number that the next frame has in the output.
    next_number: Option<u64>,
}

impl FlacRewrapper {
    /// A rewrapper that has seen nothing yet.
    pub fn new() -> FlacRewrapper {
        FlacRewrapper::default()
    }

    /// The audio format, once the header has been seen.
    pub fn info(&self) -> Option<FlacStreamInfo> {
        self.info
    }

    /// The song that the stream announced last, as soon as its tags have been read: before any
    /// audio of it, so that the start of a stream is enough to tell whether it names its songs.
    pub(crate) fn announced_track(&self) -> Option<&TrackInfo> {
        self.last_track.as_ref()
    }

    /// Whether a later track had another audio format than the first. Decoders may not cope.
    #[cfg(test)]
    pub(crate) fn format_changed(&self) -> bool {
        self.format_changed
    }

    /// Adds Ogg FLAC bytes and returns the plain FLAC bytes they make possible (maybe none).
    pub fn push(&mut self, data: &[u8]) -> Result<Vec<u8>, StreamError> {
        let segments = self.push_frames(data)?;
        Ok(segments.into_iter().flat_map(|s| s.bytes).collect())
    }

    /// Like [`push`](Self::push), but in pieces that say how much audio each one holds.
    pub fn push_frames(&mut self, data: &[u8]) -> Result<Vec<Segment>, StreamError> {
        self.received += data.len();
        self.pages.push(data);
        let mut out = Vec::new();
        while let Some(page) = self.pages.next_page() {
            self.page(&page, &mut out)?;
        }
        if !self.header_written && self.received > MAX_BEFORE_HEADER {
            return Err(StreamError::NoHeader);
        }
        Ok(out)
    }

    /// Prepares for the same station on a new connection: what was half read is forgotten, but
    /// the plain FLAC header has been written and is not written again.
    pub fn restart(&mut self) {
        self.pages = PageReader::new();
        self.packets = PacketReader::new();
        self.serial = None;
    }

    fn page(&mut self, page: &Page, out: &mut Vec<Segment>) -> Result<(), StreamError> {
        if page.first() {
            // a new logical stream: the packet in progress is over, and headers follow
            self.serial = Some(page.serial);
            self.packets.reset();
            self.numbering = None;
        } else if self.serial != Some(page.serial) {
            // before the first header, or another stream in a multiplexed file
            return Ok(());
        }
        for packet in self.packets.packets(page) {
            if packet.len() > MAX_PACKET {
                return Err(StreamError::Protocol("a packet is too large".into()));
            }
            self.packet(&packet, page.first(), out)?;
        }
        Ok(())
    }

    fn packet(
        &mut self,
        packet: &[u8],
        first_page: bool,
        out: &mut Vec<Segment>,
    ) -> Result<(), StreamError> {
        // the first packet of a logical stream is the mapping header
        if first_page && packet.first() == Some(&0x7F) {
            if packet.get(1..5) != Some(b"FLAC") || packet.len() < 51 {
                return Err(StreamError::NotOggFlac);
            }
            let streaminfo = &packet[17..51];
            let info = FlacStreamInfo::parse(streaminfo).ok_or(StreamError::NotOggFlac)?;
            match self.info {
                None => self.info = Some(info),
                Some(first) if first != info => self.format_changed = true,
                Some(_) => {}
            }
            if !self.header_written {
                // "fLaC", then the only metadata block, STREAMINFO, marked as the last one
                let mut header = b"fLaC".to_vec();
                header.extend_from_slice(&[0x80, 0x00, 0x00, 34]);
                header.extend_from_slice(streaminfo);
                out.push(Segment {
                    bytes: header,
                    samples: 0,
                    track: None,
                });
                self.header_written = true;
            }
            return Ok(());
        }
        if first_page && !self.header_written {
            return Err(StreamError::NotOggFlac);
        }
        // an audio frame starts with the sync code 0b11111111111110
        let is_frame = packet.len() >= 2 && packet[0] == 0xFF && packet[1] & 0xFC == 0xF8;
        if is_frame && self.header_written {
            out.push(Segment {
                bytes: self.numbered(packet),
                samples: frame_samples(packet).unwrap_or(0),
                track: self.pending_track.take(),
            });
        } else if !is_frame && packet.len() > 4 && packet[0] & 0x7F == 4 {
            // a Vorbis comment block (type 4): what the station says about the song that follows
            if let Some(comments) = parse_vorbis_comment(&packet[4..]) {
                let track = TrackInfo::from_comments(&comments);
                if !track.is_empty() {
                    self.last_track = Some(track.clone());
                    self.pending_track = Some(track);
                }
            }
        }
        // any other metadata block (seek table, padding, ...) is not needed
        Ok(())
    }

    /// The frame as it goes out. Every song of a live stream is a stream of its own, and its
    /// frames are numbered from 0 again; in one plain FLAC stream the numbers have to go on, as
    /// a decoder that checks them stops at the place where they start over.
    fn numbered(&mut self, frame: &[u8]) -> Vec<u8> {
        let Some(header) = parse_frame_header(frame) else {
            return frame.to_vec();
        };
        let numbering = *self.numbering.get_or_insert(Numbering {
            from: header.number,
            to: self.next_number.unwrap_or(header.number),
        });
        let Some(number) = header
            .number
            .checked_sub(numbering.from)
            .map(|n| n + numbering.to)
        else {
            return frame.to_vec();
        };
        let step = if header.variable {
            u64::from(frame_samples(frame).unwrap_or(0))
        } else {
            1
        };
        self.next_number = Some(number + step);
        if number == header.number {
            frame.to_vec()
        } else {
            with_frame_number(frame, header, number)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::ogg::testing::page;
    use super::*;

    /// A mapping header packet for the given format.
    fn mapping(rate: u32, channels: u8, bits: u8) -> Vec<u8> {
        let mut streaminfo = vec![0u8; 34];
        streaminfo[10] = (rate >> 12) as u8;
        streaminfo[11] = (rate >> 4) as u8;
        streaminfo[12] =
            (((rate & 0xF) as u8) << 4) | (((channels - 1) & 7) << 1) | ((bits - 1) >> 4);
        streaminfo[13] = ((bits - 1) & 0x0F) << 4;
        let mut packet = vec![0x7F];
        packet.extend_from_slice(b"FLAC");
        packet.extend_from_slice(&[1, 0, 0, 2]);
        packet.extend_from_slice(b"fLaC");
        packet.extend_from_slice(&[0, 0, 0, 34]);
        packet.extend_from_slice(&streaminfo);
        packet
    }

    fn frame(tag: u8) -> Vec<u8> {
        vec![0xFF, 0xF8, tag, tag, tag]
    }

    fn comments() -> Vec<u8> {
        vec![0x84, 0, 0, 4, b'a', b'b', b'c', b'd']
    }

    #[test]
    fn streaminfo_is_read() {
        let info = FlacStreamInfo::parse(&mapping(96_000, 2, 24)[17..51]).unwrap();
        assert_eq!(
            info,
            FlacStreamInfo {
                sample_rate: 96_000,
                channels: 2,
                bits_per_sample: 24
            }
        );
        let info = FlacStreamInfo::parse(&mapping(44_100, 1, 16)[17..51]).unwrap();
        assert_eq!(
            (info.sample_rate, info.channels, info.bits_per_sample),
            (44_100, 1, 16)
        );
        assert_eq!(FlacStreamInfo::parse(&[0; 5]), None);
    }

    #[test]
    fn a_stream_becomes_a_plain_flac_stream() {
        let bytes = [
            page(2, 1, &[&mapping(48_000, 2, 16)]),
            page(0, 1, &[&comments()]),
            page(0, 1, &[&frame(1), &frame(2)]),
            page(0, 1, &[&frame(3)]),
        ]
        .concat();
        let mut rewrapper = FlacRewrapper::new();
        let out = rewrapper.push(&bytes).unwrap();
        assert_eq!(&out[..4], b"fLaC");
        assert_eq!(&out[4..8], &[0x80, 0, 0, 34]);
        assert_eq!(out.len(), 4 + 4 + 34 + 15);
        assert_eq!(&out[42..], [frame(1), frame(2), frame(3)].concat());
        assert_eq!(rewrapper.info().unwrap().sample_rate, 48_000);
    }

    #[test]
    fn it_works_with_data_in_small_pieces() {
        let bytes = [
            page(2, 1, &[&mapping(44_100, 2, 16)]),
            page(0, 1, &[&frame(7)]),
        ]
        .concat();
        let mut rewrapper = FlacRewrapper::new();
        let mut out = Vec::new();
        for piece in bytes.chunks(3) {
            out.extend(rewrapper.push(piece).unwrap());
        }
        assert_eq!(&out[42..], frame(7));
    }

    #[test]
    fn a_new_track_does_not_repeat_the_header() {
        let bytes = [
            page(2, 1, &[&mapping(44_100, 2, 16)]),
            page(0, 1, &[&frame(1)]),
            page(4, 1, &[&frame(2)]),
            // the next track: a new logical stream with a new serial and header
            page(2, 2, &[&mapping(44_100, 2, 16)]),
            page(0, 2, &[&comments()]),
            page(0, 2, &[&frame(3)]),
        ]
        .concat();
        let mut rewrapper = FlacRewrapper::new();
        let out = rewrapper.push(&bytes).unwrap();
        assert_eq!(out.iter().filter(|_| true).count(), 42 + 15);
        assert_eq!(&out[42..], [frame(1), frame(2), frame(3)].concat());
        assert!(!rewrapper.format_changed());
    }

    #[test]
    fn a_change_of_format_is_noticed() {
        let bytes = [
            page(2, 1, &[&mapping(44_100, 2, 16)]),
            page(2, 2, &[&mapping(96_000, 2, 24)]),
        ]
        .concat();
        let mut rewrapper = FlacRewrapper::new();
        rewrapper.push(&bytes).unwrap();
        assert!(rewrapper.format_changed());
    }

    #[test]
    fn other_ogg_codecs_are_refused() {
        let mut vorbis = vec![0x7F];
        vorbis.extend_from_slice(b"XXXX");
        vorbis.extend_from_slice(&[0; 60]);
        let mut rewrapper = FlacRewrapper::new();
        assert_eq!(
            rewrapper.push(&page(2, 1, &[&vorbis])),
            Err(StreamError::NotOggFlac)
        );
    }

    #[test]
    fn frames_before_any_header_are_ignored_and_endless_data_is_an_error() {
        let mut rewrapper = FlacRewrapper::new();
        // pages of a stream whose beginning was missed
        assert_eq!(
            rewrapper.push(&page(0, 9, &[&frame(1)])).unwrap(),
            Vec::<u8>::new()
        );
        let junk = vec![0u8; 64 * 1024];
        let mut result = Ok(Vec::new());
        for _ in 0..10 {
            result = rewrapper.push(&junk);
            if result.is_err() {
                break;
            }
        }
        assert_eq!(result, Err(StreamError::NoHeader));
    }

    /// A header of a frame whose number is `number`, with the block size and the rate told
    /// after it (`code`: the byte of the block size and the rate).
    fn header_with(number: u64, code: u8, after: &[u8]) -> Vec<u8> {
        let mut frame = vec![0xFF, 0xF8, code, 0x00];
        frame.extend(encode_frame_number(number));
        frame.extend_from_slice(after);
        frame.extend_from_slice(&[0, 0, 0]);
        frame
    }

    #[test]
    fn a_frame_number_is_read_back_whatever_the_number_of_bytes_it_took() {
        for (number, bytes) in [
            (5, 1),
            (0x7F, 1),
            (0x80, 2),
            (0x7FF, 2),
            (0x800, 3),
            (0xFFFF, 3),
            (0x1_0000, 4),
            (0x1F_FFFF, 4),
            (0x20_0000, 5),
            (0x3FF_FFFF, 5),
            (0x400_0000, 6),
            (0x7FFF_FFFF, 6),
            (0x8000_0000, 7),
        ] {
            let header = parse_frame_header(&header_with(number, 0xC0, &[])).unwrap();
            assert_eq!(header.number, number);
            assert_eq!(header.number_len, bytes);
        }
    }

    #[test]
    fn the_block_size_and_the_rate_told_after_the_number_are_stepped_over() {
        // block size in 1 byte (code 6) and the rate in 1 byte (code 12)
        let header = parse_frame_header(&header_with(1, 0x6C, &[9, 9])).unwrap();
        assert_eq!(header.len, 4 + 1 + 1 + 1 + 1);
        // block size in 2 bytes (code 7) and the rate in 2 bytes (code 13 and 14)
        for rate in [0x7D, 0x7E] {
            let header = parse_frame_header(&header_with(1, rate, &[9, 9, 9, 9])).unwrap();
            assert_eq!(header.len, 4 + 1 + 2 + 2 + 1);
        }
    }

    #[test]
    fn a_number_that_is_not_in_the_code_is_not_a_frame() {
        // 0x80 is a continuation byte, not the start of a number
        let mut frame = header_with(1, 0xC0, &[]);
        frame[4] = 0x80;
        assert!(parse_frame_header(&frame).is_none());
        // the block size is told after the number: that cannot be found
        frame[2] = 0x60;
        assert!(frame_samples(&frame).is_none());
        // the first byte says two, the second is not a continuation
        let mut frame = header_with(0x80, 0xC0, &[]);
        frame[5] = 0x41;
        assert!(parse_frame_header(&frame).is_none());
    }

    #[test]
    fn the_block_size_told_after_a_number_of_any_length_is_read() {
        for number in [5, 0x80, 0x800, 0x1_0000, 0x20_0000, 0x400_0000, 0x8000_0000] {
            let one = header_with(number, 0x60, &[0x0F]);
            assert_eq!(frame_samples(&one), Some(16), "{number:#x}");
            let two = header_with(number, 0x70, &[0x01, 0x00]);
            assert_eq!(frame_samples(&two), Some(257), "{number:#x}");
        }
    }
}
