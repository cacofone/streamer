//! What is found out about each renderer, and what a person chose for it.
//!
//! A renderer does not say what it takes (its list of types does not hold sample rates or bit
//! depths), so it is found out: the best format is tried first, and when the renderer does not
//! play it, 16-bit/44.1 kHz. What worked is kept for this renderer, in the configuration file,
//! and used from the first station on the next run.
//!
//! A person sets two things per speaker, the [`SpeakerSettings`]: whether the stream goes
//! through this computer ([`Playback::Relay`], the default) or the speaker fetches the station
//! itself ([`Playback::Direct`]), and the streaming [`Quality`]: Auto, or one fixed format that
//! is never lowered.
//!
//! [`FormatCaps`] is the memory of all this. The player owns one and hands a copy of the handle to
//! whatever starts a stream; all copies share the same memory. Nothing here is global: two players
//! (two tests, say) do not see each other's renderers.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::stream::pcm::OutputFormat;

/// How a speaker is played to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Playback {
    /// The stream goes through this computer, as WAV.
    #[default]
    Relay,
    /// The speaker is given the station's own address and fetches it itself.
    Direct,
}

impl Playback {
    /// `relay` or `direct`.
    pub fn as_str(self) -> &'static str {
        match self {
            Playback::Relay => "relay",
            Playback::Direct => "direct",
        }
    }

    /// Reads `relay` or `direct`.
    pub fn parse(text: &str) -> Option<Playback> {
        match text {
            "relay" => Some(Playback::Relay),
            "direct" => Some(Playback::Direct),
            _ => None,
        }
    }
}

/// The format of the stream sent through this computer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Quality {
    /// The best format, and 16-bit/44.1 kHz when the speaker does not play it; what works is
    /// remembered.
    #[default]
    Auto,
    /// This format, never lowered.
    Fixed(OutputFormat),
}

/// What a person chose for one speaker.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpeakerSettings {
    /// Relay or direct.
    pub playback: Playback,
    /// Auto, or a fixed format.
    pub quality: Quality,
}

/// What was found out about a renderer, and what was chosen for it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Learned {
    /// The best format it plays; none is known.
    cap: Option<OutputFormat>,
    settings: SpeakerSettings,
}

/// What each renderer (by its uuid) was found to take, and which of these are new.
#[derive(Debug, Default)]
struct Known {
    by_uuid: HashMap<String, Learned>,
    /// The renderers whose entry changed since [`FormatCaps::take_changed`], each once.
    changed: Vec<String>,
}

impl Known {
    fn mark_changed(&mut self, uuid: &str) {
        if !self.changed.iter().any(|c| c == uuid) {
            self.changed.push(uuid.to_string());
        }
    }

    /// Changes one renderer's entry, and marks it as changed when `change` made a difference.
    fn update(&mut self, uuid: &str, change: impl FnOnce(&mut Learned)) {
        let old = self.by_uuid.get(uuid).copied().unwrap_or_default();
        let mut new = old;
        change(&mut new);
        if new != old {
            self.by_uuid.insert(uuid.to_string(), new);
            self.mark_changed(uuid);
        }
    }
}

/// What a renderer is known to take: a handle on memory that is shared by all its copies.
#[derive(Debug, Clone, Default)]
pub struct FormatCaps {
    known: Arc<Mutex<Known>>,
}

/// One renderer's entry as it is kept in the configuration file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Entry<'a> {
    /// Its uuid.
    pub uuid: &'a str,
    /// The best format that is known (none when it takes the best there is).
    pub cap: Option<OutputFormat>,
    /// What was chosen for it.
    pub settings: SpeakerSettings,
}

impl FormatCaps {
    /// An empty memory: nothing is known about any renderer.
    pub fn new() -> FormatCaps {
        FormatCaps::default()
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Tells what the configuration file says about renderers.
    pub(crate) fn seed<'a>(&self, entries: impl IntoIterator<Item = Entry<'a>>) {
        self.known().by_uuid.extend(entries.into_iter().map(|e| {
            (
                e.uuid.to_string(),
                Learned {
                    cap: e.cap,
                    settings: e.settings,
                },
            )
        }));
    }

    /// What changed since the last call, to be written to the configuration file.
    pub(crate) fn take_changed(&self) -> Vec<(String, Option<OutputFormat>, SpeakerSettings)> {
        let mut known = self.known();
        let changed = std::mem::take(&mut known.changed);
        changed
            .into_iter()
            .filter_map(|uuid| known.by_uuid.get(&uuid).map(|l| (uuid, l.cap, l.settings)))
            .collect()
    }

    /// The limit that was found for a renderer: the best format it was found to take, when that
    /// is less than the best there is.
    pub fn limit(&self, uuid: &str) -> Option<OutputFormat> {
        self.known().by_uuid.get(uuid).and_then(|l| l.cap)
    }

    /// What was chosen for a renderer; the defaults when nothing was.
    pub fn settings(&self, uuid: &str) -> SpeakerSettings {
        self.known()
            .by_uuid
            .get(uuid)
            .map(|l| l.settings)
            .unwrap_or_default()
    }

    /// Forgets the format that was found for a renderer: the best one is tried again, and the
    /// limit found out again. It is part of what [`FormatCaps::take_changed`] reports, when it
    /// is a change.
    pub fn forget_limit(&self, uuid: &str) {
        self.known().update(uuid, |l| l.cap = None);
    }

    /// Chooses how a renderer is played to.
    pub fn set_playback(&self, uuid: &str, playback: Playback) {
        self.known()
            .update(uuid, |l| l.settings.playback = playback);
    }

    /// Chooses the quality that is sent to a renderer.
    pub fn set_quality(&self, uuid: &str, quality: Quality) {
        self.known().update(uuid, |l| l.settings.quality = quality);
    }

    /// Records that a renderer plays `cap` at most, if that is less than what is known. Returns
    /// what the renderer is now known to take at most.
    pub(crate) fn learn_cap(&self, uuid: &str, cap: OutputFormat) -> OutputFormat {
        let mut known = self.known();
        let old = known.by_uuid.get(uuid).copied().unwrap_or_default();
        let merged = match old.cap {
            Some(old) => OutputFormat {
                rate: old.rate.min(cap.rate),
                bits: old.bits.min(cap.bits),
            },
            None => cap,
        };
        known.update(uuid, |l| l.cap = Some(merged));
        merged
    }
}

/// The step of [`OutputFormat::LADDER`] to start at for a renderer with this cap.
pub(crate) fn step_for(cap: Option<OutputFormat>) -> usize {
    cap.map_or(0, |cap| {
        OutputFormat::LADDER
            .iter()
            .position(|l| l.rate <= cap.rate && l.bits <= cap.bits)
            .unwrap_or(OutputFormat::LADDER.len() - 1)
    })
}

/// The best format on the ladder that is lower than `format` in rate or in depth.
pub(crate) fn below(format: OutputFormat) -> Option<OutputFormat> {
    OutputFormat::LADDER
        .iter()
        .copied()
        .find(|l| l.rate < format.rate || l.bits < format.bits)
}

#[cfg(test)]
mod tests {
    use super::*;

    const UUID: &str = "renderer-1";

    fn at(rate: u32, bits: u16) -> OutputFormat {
        OutputFormat { rate, bits }
    }

    #[test]
    fn a_limit_can_be_forgotten_and_the_file_is_told() {
        let caps = FormatCaps::new();
        caps.learn_cap(UUID, at(48_000, 24));
        assert_eq!(caps.limit(UUID), Some(at(48_000, 24)));
        caps.take_changed();
        caps.forget_limit(UUID);
        assert_eq!(caps.limit(UUID), None);
        assert_eq!(step_for(caps.limit(UUID)), 0);
        assert_eq!(
            caps.take_changed(),
            vec![(UUID.to_string(), None, SpeakerSettings::default())]
        );
        // nothing is written when there was no limit
        caps.forget_limit(UUID);
        assert!(caps.take_changed().is_empty());
    }

    #[test]
    fn the_choices_are_kept_apart_from_what_is_found_and_written_once() {
        let caps = FormatCaps::new();
        assert_eq!(caps.settings(UUID), SpeakerSettings::default());
        caps.learn_cap(UUID, at(48_000, 24));
        caps.take_changed();
        caps.set_playback(UUID, Playback::Direct);
        caps.set_quality(UUID, Quality::Fixed(at(96_000, 24)));
        let settings = SpeakerSettings {
            playback: Playback::Direct,
            quality: Quality::Fixed(at(96_000, 24)),
        };
        assert_eq!(caps.settings(UUID), settings);
        // what was found is not touched, and a choice is reported once
        assert_eq!(caps.limit(UUID), Some(at(48_000, 24)));
        assert_eq!(
            caps.take_changed(),
            vec![(UUID.to_string(), Some(at(48_000, 24)), settings)]
        );
        // the same choice again changes nothing
        caps.set_playback(UUID, Playback::Direct);
        assert!(caps.take_changed().is_empty());
    }

    #[test]
    fn a_renderer_with_a_cap_starts_at_the_best_step_it_takes() {
        let cap = |rate, bits| Some(OutputFormat { rate, bits });
        assert_eq!(step_for(None), 0);
        assert_eq!(step_for(cap(48_000, 16)), 3);
        assert_eq!(step_for(cap(96_000, 24)), 1);
        assert_eq!(step_for(cap(44_100, 16)), 4);
        // what the ladder does not hold is taken down to the step below it
        assert_eq!(step_for(cap(48_000, 24)), 2);
    }

    #[test]
    fn what_is_learned_about_a_renderer_only_goes_down_and_is_reported_once() {
        let caps = FormatCaps::new();
        assert_eq!(caps.limit(UUID), None);
        let first = caps.learn_cap(UUID, OutputFormat::LADDER[1]);
        assert_eq!(first, OutputFormat::LADDER[1]);
        // a higher cap does not raise it
        assert_eq!(caps.learn_cap(UUID, OutputFormat::LADDER[0]), first);
        let lower = caps.learn_cap(UUID, OutputFormat::LADDER[3]);
        assert_eq!(lower, OutputFormat::LADDER[3]);
        assert_eq!(
            caps.take_changed(),
            vec![(
                UUID.to_string(),
                Some(OutputFormat::LADDER[3]),
                SpeakerSettings::default()
            )]
        );
        assert!(caps.take_changed().is_empty());
        assert_eq!(below(OutputFormat::HI_RES), Some(OutputFormat::LADDER[1]));
        assert_eq!(below(OutputFormat::LADDER[4]), None);
    }

    #[test]
    fn the_copies_of_a_handle_share_what_is_learned_and_two_memories_do_not() {
        let one = FormatCaps::new();
        let copy = one.clone();
        let other = FormatCaps::new();
        copy.learn_cap(UUID, OutputFormat::LADDER[2]);
        assert_eq!(one.limit(UUID), Some(OutputFormat::LADDER[2]));
        assert_eq!(other.limit(UUID), None);
    }

    #[test]
    fn what_the_file_says_is_known_from_the_start() {
        let caps = FormatCaps::new();
        let settings = SpeakerSettings {
            playback: Playback::Direct,
            quality: Quality::Auto,
        };
        caps.seed([Entry {
            uuid: UUID,
            cap: Some(OutputFormat::LADDER[3]),
            settings,
        }]);
        assert_eq!(caps.limit(UUID), Some(OutputFormat::LADDER[3]));
        assert_eq!(caps.settings(UUID), settings);
        // what was read is not written back
        assert!(caps.take_changed().is_empty());
    }
}
