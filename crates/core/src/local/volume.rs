//! The volume of a card, which has a few steps, as the player's 0 to 100.
//!
//! The player asks for a level and for steps of one. A card with 16 steps cannot show every
//! level, and a request that rounds to the step it is at would change nothing: six presses of
//! "up" would do nothing. So a request that rounds to the same step still moves one step, in the
//! direction that was asked.

use super::output::{Mixer, SinkError};

/// The level (0 to 100) that a step shows.
pub(crate) fn level_of(step: u32, steps: u32) -> u8 {
    if steps <= 1 {
        return 100;
    }
    u8::try_from((step.min(steps - 1) * 100 + (steps - 1) / 2) / (steps - 1)).unwrap_or(100)
}

/// The step nearest to a level.
fn step_of(level: u8, steps: u32) -> u32 {
    if steps <= 1 {
        return 0;
    }
    (u32::from(level.min(100)) * (steps - 1) + 50) / 100
}

/// The step that a request for `level` goes to, from the step `current`.
pub(crate) fn target_step(level: u8, current: u32, steps: u32) -> u32 {
    let nearest = step_of(level, steps);
    if nearest != current || steps <= 1 {
        return nearest;
    }
    // the request rounds to where it is: it still moves one step the way it asked
    let shown = level_of(current, steps);
    if level > shown {
        (current + 1).min(steps - 1)
    } else if level < shown {
        current.saturating_sub(1)
    } else {
        current
    }
}

/// Sets the volume to `level`; returns the level that the card shows afterwards.
pub(crate) fn set_level(mixer: &dyn Mixer, level: u8) -> Result<u8, SinkError> {
    let steps = mixer.steps();
    let step = target_step(level, mixer.get()?, steps);
    mixer.set(step)?;
    Ok(level_of(step, steps))
}
