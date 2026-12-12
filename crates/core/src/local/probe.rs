//! Reading what a card declares: the list of cards, and the modes it plays.
//!
//! The text is what the Linux kernel prints for a USB sound card (`/proc/asound/cardN/stream0`).
//! It is read as far as is needed and no further: a line that is not understood is skipped.

use crate::stream::pcm::{ModeSet, OutputFormat};

/// The cards of the list (`/proc/asound/cards`) as number, id and name:
/// `" 4 [USB_1          ]: USB-Audio - USB Headphones"` is `(4, "USB_1", "USB Headphones")`.
pub fn parse_cards(text: &str) -> Vec<(u32, String, String)> {
    let mut cards = Vec::new();
    for line in text.lines() {
        let Some((head, rest)) = line.split_once(':') else {
            continue;
        };
        let Some((number, id)) = head.trim().split_once('[') else {
            continue;
        };
        let (Ok(number), Some(id)) = (number.trim().parse::<u32>(), id.strip_suffix(']')) else {
            continue;
        };
        let name = rest
            .split_once(" - ")
            .map_or(rest, |(_, name)| name)
            .trim()
            .to_string();
        cards.push((number, id.trim().to_string(), name));
    }
    cards
}

/// How a list of rates is written: `48000, 44100`, `44100 - 192000`, or
/// `44100 - 192000 (continuous)`. A range gives the standard rates inside it.
fn parse_rates(text: &str) -> Vec<u32> {
    let text = text.split('(').next().unwrap_or("").trim();
    if let Some((low, high)) = text.split_once('-') {
        let (Ok(low), Ok(high)) = (low.trim().parse::<u32>(), high.trim().parse::<u32>()) else {
            return Vec::new();
        };
        return ModeSet::RATES
            .iter()
            .copied()
            .filter(|rate| (low..=high).contains(rate))
            .collect();
    }
    text.split(',')
        .filter_map(|rate| rate.trim().parse().ok())
        .collect()
}

/// The bit depth that a format name stands for, when the sink can write it: `S16_LE` is 16 and
/// `S24_3LE` (three bytes a sample) is 24. The four-byte forms are not written yet.
fn bits_of(format: &str) -> Option<u16> {
    match format {
        "S16_LE" => Some(16),
        "S24_3LE" => Some(24),
        _ => None,
    }
}

/// The stereo playback modes of a card, from its `stream0`: each (rate, depth) once, the highest
/// first. Capture modes and modes with another number of channels are left out.
pub fn parse_stream0(text: &str) -> Vec<OutputFormat> {
    let mut modes: Vec<OutputFormat> = Vec::new();
    let mut playback = false;
    // what the interface that is being read says so far
    let mut formats: Vec<u16> = Vec::new();
    let mut channels = 0u32;
    let mut rates: Vec<u32> = Vec::new();
    let mut flush =
        |formats: &mut Vec<u16>, channels: &mut u32, rates: &mut Vec<u32>, playback: bool| {
            if playback && *channels == 2 {
                for bits in formats.iter() {
                    for rate in rates.iter() {
                        let mode = OutputFormat {
                            rate: *rate,
                            bits: *bits,
                        };
                        if !modes.contains(&mode) {
                            modes.push(mode);
                        }
                    }
                }
            }
            formats.clear();
            rates.clear();
            *channels = 0;
        };
    for line in text.lines() {
        let trimmed = line.trim();
        // a direction starts at the left edge
        if !line.starts_with(' ') && trimmed.ends_with(':') {
            flush(&mut formats, &mut channels, &mut rates, playback);
            playback = trimmed == "Playback:";
            continue;
        }
        if trimmed.starts_with("Interface") {
            flush(&mut formats, &mut channels, &mut rates, playback);
        } else if let Some(names) = trimmed.strip_prefix("Format:") {
            formats = names.split_whitespace().filter_map(bits_of).collect();
        } else if let Some(count) = trimmed.strip_prefix("Channels:") {
            channels = count.trim().parse().unwrap_or(0);
        } else if let Some(list) = trimmed.strip_prefix("Rates:") {
            rates = parse_rates(list);
        }
    }
    flush(&mut formats, &mut channels, &mut rates, playback);
    modes.sort_by_key(|mode| std::cmp::Reverse((mode.rate, mode.bits)));
    modes
}
