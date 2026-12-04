//! The Ogg FLAC to plain FLAC re-wrap, checked against files made by ffmpeg: the frames must be
//! the same bytes as in ffmpeg's own plain FLAC of the same audio.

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

#[test]
fn a_chained_stream_has_one_header_and_all_frames() {
    let out = rewrap(CHAINED, 1500);
    let expected = [frames(FLAC_440), frames(FLAC_880)].concat();
    assert_eq!(&out[42..], expected);
    assert_eq!(out.iter().take(42).count(), 42);
    assert_eq!(out.windows(4).filter(|w| w == b"fLaC").count(), 1);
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
