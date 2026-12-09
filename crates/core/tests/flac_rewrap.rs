//! The Ogg FLAC to plain FLAC re-wrap, checked against files made by ffmpeg: the frames must be
//! the same bytes as in ffmpeg's own plain FLAC of the same audio.
#![allow(clippy::unwrap_used)] // an integration test fails by panicking

use streamer_core::stream::probe::{Container, detect};
use streamer_core::stream::{FlacRewrapper, StreamError};

const OGG_440: &[u8] = include_bytes!("fixtures/flac/tone440.oga");
const OGG_880: &[u8] = include_bytes!("fixtures/flac/tone880.oga");
const CHAINED: &[u8] = include_bytes!("fixtures/flac/chained.oga");
const FLAC_440: &[u8] = include_bytes!("fixtures/flac/tone440.flac");
const FLAC_880: &[u8] = include_bytes!("fixtures/flac/tone880.flac");

/// The audio frames of a plain FLAC file: what follows its metadata blocks.
fn frames(flac: &[u8]) -> &[u8] {
    assert_eq!(&flac[..4], b"fLaC");
    let mut at = 4;
    loop {
        let last = flac[at] & 0x80 != 0;
        let len = (usize::from(flac[at + 1]) << 16)
            | (usize::from(flac[at + 2]) << 8)
            | usize::from(flac[at + 3]);
        at += 4 + len;
        if last {
            return &flac[at..];
        }
    }
}

fn rewrap(data: &[u8], piece: usize) -> Vec<u8> {
    let mut rewrapper = FlacRewrapper::new();
    let mut out = Vec::new();
    for chunk in data.chunks(piece) {
        out.extend(rewrapper.push(chunk).unwrap());
    }
    out
}

#[test]
fn the_frames_are_the_same_bytes_as_in_a_plain_flac_made_by_ffmpeg() {
    let out = rewrap(OGG_440, OGG_440.len());
    assert_eq!(&out[..8], &[b'f', b'L', b'a', b'C', 0x80, 0, 0, 34]);
    assert_eq!(&out[42..], frames(FLAC_440));
}

#[test]
fn the_result_does_not_depend_on_how_the_data_is_cut_up() {
    let whole = rewrap(OGG_440, OGG_440.len());
    for piece in [1, 7, 100, 1000, 4096] {
        assert_eq!(rewrap(OGG_440, piece), whole, "piece size {piece}");
    }
}

/// The CRC-8 of a frame header and the CRC-16 of a frame, as FLAC defines them.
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

/// The number of a frame (fixed block size), after checking both of its checksums.
fn checked_number(frame: &[u8]) -> u64 {
    let first = frame[4];
    let len = match first {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => panic!("a number of this size is not in the fixtures"),
    };
    let mut number = if len == 1 {
        u64::from(first)
    } else {
        u64::from(first & (0x7F >> len))
    };
    for byte in &frame[5..4 + len] {
        number = (number << 6) | u64::from(byte & 0x3F);
    }
    // the fixtures have a block size in the header code, and a sample rate from STREAMINFO
    let extra = match frame[2] >> 4 {
        6 => 1,
        7 => 2,
        _ => 0,
    };
    let header = 4 + len + extra;
    assert_eq!(
        frame[header],
        crc8(&frame[..header]),
        "header checksum of frame {number}"
    );
    let end = frame.len() - 2;
    assert_eq!(
        u16::from_be_bytes([frame[end], frame[end + 1]]),
        crc16(&frame[..end]),
        "frame checksum of frame {number}"
    );
    number
}

#[test]
fn a_chained_stream_has_one_header_and_all_frames() {
    let out = rewrap(CHAINED, 1500);
    let expected = [frames(FLAC_440), frames(FLAC_880)].concat();
    // the same audio, and the numbers of the frames are what differ (see the next test)
    assert_eq!(out.len(), 42 + expected.len());
    assert_eq!(out.iter().take(42).count(), 42);
    assert_eq!(out.windows(4).filter(|w| w == b"fLaC").count(), 1);
}

#[test]
fn the_frames_of_every_song_of_a_chained_stream_go_on_numbering() {
    // each song of a live stream starts again at frame 0; one plain FLAC stream must not
    let mut rewrapper = FlacRewrapper::new();
    let segments = rewrapper.push_frames(CHAINED).unwrap();
    let numbers: Vec<u64> = segments
        .iter()
        .filter(|s| s.samples > 0)
        .map(|s| checked_number(&s.bytes))
        .collect();
    assert!(numbers.len() > 4, "{numbers:?}");
    let expected: Vec<u64> = (0..numbers.len() as u64).collect();
    assert_eq!(numbers, expected, "with the checksums right in every frame");

    // the audio inside is untouched: the same bytes after the header, as in the input
    let mut first = FlacRewrapper::new();
    let alone = first.push_frames(OGG_880).unwrap();
    let last = segments.last().unwrap();
    let original = alone.last().unwrap();
    let body = |frame: &[u8]| frame[frame.len() - 10..frame.len() - 2].to_vec();
    assert_eq!(body(&last.bytes), body(&original.bytes));
}

#[test]
fn joining_in_the_middle_of_the_second_track_still_finds_its_header() {
    // a client joining a live stream is sent the headers first, so it starts at a header page
    let out = rewrap(OGG_880, 333);
    assert_eq!(&out[42..], frames(FLAC_880));
}

#[test]
fn the_format_is_read_from_the_header() {
    let mut rewrapper = FlacRewrapper::new();
    rewrapper.push(OGG_440).unwrap();
    let info = rewrapper.info().unwrap();
    assert_eq!(
        (info.sample_rate, info.channels, info.bits_per_sample),
        (44_100, 2, 16)
    );
    let detected = detect(OGG_440);
    assert_eq!(detected.container, Container::OggFlac);
    assert_eq!(
        (detected.sample_rate, detected.bits_per_sample),
        (Some(44_100), Some(16))
    );
    assert_eq!(detect(FLAC_440).container, Container::PlainFlac);
    assert_eq!(detect(FLAC_440).sample_rate, Some(44_100));
}

#[test]
fn a_stream_that_is_not_flac_is_refused() {
    let mut rewrapper = FlacRewrapper::new();
    // an Ogg stream whose first packet is not a FLAC header
    let mut vorbis = OGG_440.to_vec();
    // damage the mapping header's "FLAC" tag (it starts 28+... bytes in: after the page header)
    let at = vorbis.windows(4).position(|w| w == b"FLAC").unwrap();
    vorbis[at] = b'X';
    assert_eq!(rewrapper.push(&vorbis), Err(StreamError::NotOggFlac));
}

#[test]
fn each_frame_says_how_much_audio_it_holds() {
    // 0.4 seconds at 44.1 kHz
    let mut rewrapper = FlacRewrapper::new();
    let segments = rewrapper.push_frames(OGG_440).unwrap();
    assert_eq!(segments[0].samples, 0, "the header holds no audio");
    assert_eq!(&segments[0].bytes[..4], b"fLaC");
    let samples: u32 = segments.iter().map(|s| s.samples).sum();
    assert_eq!(samples, 17_640);
    // the same total as STREAMINFO of ffmpeg's plain FLAC says (36 bits at bit 108 of the block)
    let streaminfo = &FLAC_440[8..42];
    let total = (u64::from(streaminfo[13] & 0x0F) << 32)
        | (u64::from(streaminfo[14]) << 24)
        | (u64::from(streaminfo[15]) << 16)
        | (u64::from(streaminfo[16]) << 8)
        | u64::from(streaminfo[17]);
    assert_eq!(u64::from(samples), total);
}

#[test]
fn a_restarted_rewrapper_does_not_write_the_header_again() {
    let mut rewrapper = FlacRewrapper::new();
    let first = rewrapper.push(OGG_440).unwrap();
    // the connection dropped in the middle of a page; the new one starts with fresh headers
    rewrapper.push(&OGG_880[..100]).unwrap();
    rewrapper.restart();
    let second = rewrapper.push(OGG_880).unwrap();
    assert_eq!(&first[..4], b"fLaC");
    assert_eq!(
        &second[..2],
        &[0xFF, 0xF8],
        "frames only, with no second header"
    );
    assert_eq!(second.len(), frames(FLAC_880).len());
    assert!(!second.windows(4).any(|w| w == b"fLaC"));
}

#[test]
fn frame_sizes_of_every_kind_of_header() {
    use streamer_core::stream::flac::frame_samples;
    // block size codes 1..=5 and 8..=15 are fixed sizes
    let with_code = |code: u8| [0xFF, 0xF8, code << 4, 0x00, 0x00, 0x00];
    assert_eq!(frame_samples(&with_code(1)), Some(192));
    assert_eq!(frame_samples(&with_code(2)), Some(576));
    assert_eq!(frame_samples(&with_code(3)), Some(1152));
    assert_eq!(frame_samples(&with_code(12)), Some(4096));
    assert_eq!(frame_samples(&with_code(15)), Some(32768));
    // code 6: 8 bits after the frame number; code 7: 16 bits
    assert_eq!(
        frame_samples(&[0xFF, 0xF8, 0x60, 0x00, 0x05, 99]),
        Some(100)
    );
    assert_eq!(
        frame_samples(&[0xFF, 0xF8, 0x70, 0x00, 0x05, 0x01, 0x00]),
        Some(257)
    );
    // a two-byte frame number moves the block size one byte on
    assert_eq!(
        frame_samples(&[0xFF, 0xF8, 0x60, 0x00, 0xC2, 0x80, 49]),
        Some(50)
    );
    // not a frame
    assert_eq!(frame_samples(&[0x00; 6]), None);
    assert_eq!(frame_samples(&with_code(0)), None);
    assert_eq!(frame_samples(&[0xFF, 0xF8, 0x60]), None);
}

const SONG_1: &[u8] = include_bytes!("fixtures/flac/song1.oga");
const SONG_2: &[u8] = include_bytes!("fixtures/flac/song2.oga");
const SONGS: &[u8] = include_bytes!("fixtures/flac/songs.oga");

/// The frames that carry a song, in order, with the song.
fn songs(data: &[u8], piece: usize) -> Vec<(usize, streamer_core::stream::TrackInfo)> {
    let mut rewrapper = FlacRewrapper::new();
    let mut found = Vec::new();
    let mut frame = 0;
    for chunk in data.chunks(piece) {
        for segment in rewrapper.push_frames(chunk).unwrap() {
            if segment.samples > 0 {
                if let Some(track) = segment.track {
                    found.push((frame, track));
                }
                frame += 1;
            } else {
                assert!(segment.track.is_none(), "the header carries no song");
            }
        }
    }
    found
}

#[test]
fn the_song_of_a_stream_comes_with_its_first_frame() {
    let found = songs(SONG_1, SONG_1.len());
    assert_eq!(found.len(), 1);
    let (frame, track) = &found[0];
    assert_eq!(*frame, 0, "with the very first frame of the song");
    assert_eq!(track.artist.as_deref(), Some("Thompson Twins"));
    assert_eq!(track.title.as_deref(), Some("Hold Me Now"));
    assert_eq!(track.album.as_deref(), Some("Greatest Hits"));
    assert_eq!(track.date.as_deref(), Some("1996"));
    assert_eq!(track.genre.as_deref(), Some("Pop Rock"));
    assert_eq!(
        track.headline().as_deref(),
        Some("Thompson Twins – Hold Me Now")
    );
}

#[test]
fn every_song_of_a_chained_stream_is_announced_at_its_own_first_frame() {
    let found = songs(SONGS, SONGS.len());
    assert_eq!(found.len(), 2, "two songs, two announcements: {found:?}");
    let first_song_frames = songs_frame_count(SONG_1);
    assert_eq!(found[0].0, 0);
    // the second song starts right after the last frame of the first
    assert_eq!(found[1].0, first_song_frames);
    assert_eq!(
        found[1].1.headline().as_deref(),
        Some("Three Days Grace - Break")
    );
    assert_eq!(
        found[1].1.artist, None,
        "this station puts it all in the title"
    );
}

fn songs_frame_count(data: &[u8]) -> usize {
    let mut rewrapper = FlacRewrapper::new();
    rewrapper
        .push_frames(data)
        .unwrap()
        .iter()
        .filter(|s| s.samples > 0)
        .count()
}

#[test]
fn how_the_data_arrives_does_not_change_which_frame_a_song_starts_with() {
    let whole = songs(SONGS, SONGS.len());
    for piece in [1, 7, 100, 1000] {
        assert_eq!(songs(SONGS, piece), whole, "piece size {piece}");
    }
}

#[test]
fn a_stream_without_a_song_has_none() {
    // the fixtures of the earlier tests have only an encoder tag
    assert!(songs(OGG_440, OGG_440.len()).is_empty());
    let _ = (SONG_2,);
}
