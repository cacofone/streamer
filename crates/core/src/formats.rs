//! What is found out about each renderer: the best audio format it plays, and whether it plays an
//! `https` address that it is given.
//!
//! A renderer does not say what it takes (its list of types does not hold sample rates or bit
//! depths), so it is found out: the best format is tried first, and when the renderer closes the
//! stream without playing it, the next one down. What worked is kept for this renderer, in the
//! configuration file, and used from the first station on the next run.
//!
//! [`FormatCaps`] is the memory of this. The player owns one and hands a copy of the handle to
//! whatever starts a stream; all copies share the same memory. Nothing here is global: two players
//! (two tests, say) do not see each other's renderers.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::stream::pcm::OutputFormat;

/// What was found out about a renderer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Learned {
    /// The best format it plays; none is known.
    cap: Option<OutputFormat>,
    /// Whether it plays an `https` address it is given.
    https: bool,
}

impl Default for Learned {
    fn default() -> Learned {
        Learned {
            cap: None,
            https: true,
        }
    }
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
}

/// What a renderer is known to take: a handle on memory that is shared by all its copies.
#[derive(Debug, Clone, Default)]
pub struct FormatCaps {
    known: Arc<Mutex<Known>>,
}

/// One renderer's entry as it is kept in the configuration file: its uuid, the best format that
/// is known (none when it takes the best there is), and whether `https` addresses are played.
pub(crate) type Entry = (String, Option<OutputFormat>, bool);

impl FormatCaps {
    /// An empty memory: nothing is known about any renderer.
    pub fn new() -> FormatCaps {
        FormatCaps::default()
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Tells what the configuration file says renderers take.
    pub fn seed(&self, entries: impl IntoIterator<Item = Entry>) {
        self.known().by_uuid.extend(
            entries
                .into_iter()
                .map(|(uuid, cap, https)| (uuid, Learned { cap, https })),
        );
    }

    /// What was found out since the last call, to be written to the configuration file.
    pub(crate) fn take_changed(&self) -> Vec<Entry> {
        let mut known = self.known();
        let changed = std::mem::take(&mut known.changed);
        changed
            .into_iter()
            .filter_map(|uuid| known.by_uuid.get(&uuid).map(|l| (uuid, l.cap, l.https)))
            .collect()
    }

    /// The limit that was found for a renderer: the best format it was found to take, when that
    /// is less than the best there is.
    pub fn limit(&self, uuid: &str) -> Option<OutputFormat> {
        self.known().by_uuid.get(uuid).and_then(|l| l.cap)
    }

    /// Sets the limit of a renderer to what a person chose, whatever was found before: `None`
    /// goes back to trying the best format (and finding the limit out again). It is part of what
    /// [`FormatCaps::take_changed`] reports, when it is a change.
    pub(crate) fn set_limit(&self, uuid: &str, cap: Option<OutputFormat>) {
        let mut known = self.known();
        let old = known.by_uuid.get(uuid).copied().unwrap_or_default();
        if old.cap != cap {
            known
                .by_uuid
                .insert(uuid.to_string(), Learned { cap, ..old });
            known.mark_changed(uuid);
        }
    }

    /// Whether a renderer is thought to play an `https` address that it is given.
    pub(crate) fn takes_https(&self, uuid: &str) -> bool {
        self.known().by_uuid.get(uuid).is_none_or(|l| l.https)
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
        if old.cap != Some(merged) {
            known.by_uuid.insert(
                uuid.to_string(),
                Learned {
                    cap: Some(merged),
                    ..old
                },
            );
            known.mark_changed(uuid);
        }
        merged
    }

    /// Records that a renderer does not play an `https` address that it is given.
    pub(crate) fn learn_no_https(&self, uuid: &str) {
        let mut known = self.known();
        let old = known.by_uuid.get(uuid).copied().unwrap_or_default();
        if old.https {
            known.by_uuid.insert(
                uuid.to_string(),
                Learned {
                    https: false,
                    ..old
                },
            );
            known.mark_changed(uuid);
        }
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

/// The step to try after `step` did not work, which sent `sent`: the first one below that changes
/// what is sent. None when `sent` is as low as the ladder goes.
pub(crate) fn lower_step(step: usize, sent: OutputFormat) -> Option<usize> {
    (step + 1..OutputFormat::LADDER.len()).find(|&i| {
        let next = OutputFormat::LADDER[i];
        next.rate < sent.rate || next.bits < sent.bits
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const UUID: &str = "renderer-1";

    #[test]
    fn a_limit_can_be_cleared_and_the_file_is_told() {
        let caps = FormatCaps::new();
        let limit = OutputFormat {
            rate: 48_000,
            bits: 24,
        };
        caps.learn_cap(UUID, limit);
        assert_eq!(caps.limit(UUID), Some(limit));
        caps.take_changed();
        caps.set_limit(UUID, None);
        assert_eq!(caps.limit(UUID), None);
        assert_eq!(step_for(caps.limit(UUID)), 0);
        assert_eq!(caps.take_changed(), vec![(UUID.to_string(), None, true)]);
        // nothing is written when there was no limit
        caps.set_limit(UUID, None);
        assert!(caps.take_changed().is_empty());
    }

    #[test]
    fn a_limit_that_is_chosen_replaces_what_was_found_and_is_learned_down_from_there() {
        let caps = FormatCaps::new();
        let at = |rate, bits| OutputFormat { rate, bits };
        caps.learn_cap(UUID, at(48_000, 24));
        caps.take_changed();
        // a person can raise it as well as lower it
        caps.set_limit(UUID, Some(at(96_000, 24)));
        assert_eq!(caps.limit(UUID), Some(at(96_000, 24)));
        assert_eq!(
            caps.take_changed(),
            vec![(UUID.to_string(), Some(at(96_000, 24)), true)]
        );
        // the same choice again changes nothing
        caps.set_limit(UUID, Some(at(96_000, 24)));
        assert!(caps.take_changed().is_empty());
        // a renderer that then refuses more is found out as before
        assert_eq!(caps.learn_cap(UUID, at(48_000, 24)), at(48_000, 24));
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
            vec![(UUID.to_string(), Some(OutputFormat::LADDER[3]), true)]
        );
        assert!(caps.take_changed().is_empty());
        assert_eq!(below(OutputFormat::HI_RES), Some(OutputFormat::LADDER[1]));
        assert_eq!(below(OutputFormat::LADDER[4]), None);
    }

    #[test]
    fn a_renderer_that_refused_an_https_address_is_not_asked_again_and_it_is_kept() {
        let caps = FormatCaps::new();
        assert!(caps.takes_https(UUID));
        caps.learn_no_https(UUID);
        assert!(!caps.takes_https(UUID));
        // the format found later does not bring it back
        caps.learn_cap(UUID, OutputFormat::LADDER[3]);
        assert!(!caps.takes_https(UUID));
        assert_eq!(
            caps.take_changed(),
            vec![(UUID.to_string(), Some(OutputFormat::LADDER[3]), false)]
        );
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
        caps.seed([(UUID.to_string(), Some(OutputFormat::LADDER[3]), false)]);
        assert_eq!(caps.limit(UUID), Some(OutputFormat::LADDER[3]));
        assert!(!caps.takes_https(UUID));
        // what was read is not written back
        assert!(caps.take_changed().is_empty());
    }

    #[test]
    fn the_format_steps_down_only_where_it_changes_what_is_sent() {
        let hi = OutputFormat::HI_RES;
        // from 24/192: 24/96 is next
        assert_eq!(lower_step(0, hi), Some(1));
        // a 16-bit/44.1 station has nothing below it
        assert_eq!(lower_step(0, OutputFormat::LADDER[4]), None);
        // a 16-bit/48 station does not change at 24/48, but at 44.1 kHz
        assert_eq!(lower_step(0, OutputFormat::LADDER[3]), Some(4));
        assert_eq!(lower_step(4, OutputFormat::LADDER[4]), None);
    }
}
