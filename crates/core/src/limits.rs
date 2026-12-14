//! The time limits of the scenarios, named and kept in one place, so that they can be adjusted
//! later and shortened in tests (see `docs/scenarios.md`, "Time limits").

use std::time::Duration;

/// No speaker is fed (pause, a speaker that cannot play or is gone): after this the station
/// connection closes, the buffer is dropped and the state is Stopped.
pub const HOLD: Duration = Duration::from_secs(10 * 60);
/// Length of the FIFO: the most the listener is behind live.
pub const BUFFER: Duration = Duration::from_secs(5);
/// Longest wait for a speaker that accepted the stream to sound, then a speaker failure.
pub const SPEAKER_START: Duration = Duration::from_secs(10);
/// A speaker that stops answering for this long is gone.
pub const GONE: Duration = Duration::from_secs(30);

/// The limits that a player uses; tests shorten them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// See [`HOLD`].
    pub hold: Duration,
    /// See [`BUFFER`].
    pub buffer: Duration,
    /// See [`SPEAKER_START`].
    pub speaker_start: Duration,
    /// See [`GONE`].
    pub gone: Duration,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            hold: HOLD,
            buffer: BUFFER,
            speaker_start: SPEAKER_START,
            gone: GONE,
        }
    }
}
