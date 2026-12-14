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
/// Longest wait for a station to send audio, then a station failure.
pub const STATION_START: Duration = Duration::from_secs(10);
/// Longest wait for a dropped station to come back, then a station failure.
pub const RECONNECT: Duration = Duration::from_secs(20);
/// The speaker search at server start, for the remembered speaker.
pub const SEARCH: Duration = Duration::from_secs(5);
/// How long a notice stays visible. The page holds it for this long (`NOTICE_MS` in
/// `assets/js/parts/part_toast.js`).
pub const NOTICE: Duration = Duration::from_secs(4);
/// Longest delay before a change shows on the other interfaces, or a change made on the speaker
/// shows on the interface: how often the state of the speaker is read.
pub const SYNC: Duration = Duration::from_secs(1);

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
    /// See [`RECONNECT`].
    pub reconnect: Duration,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            hold: HOLD,
            buffer: BUFFER,
            speaker_start: SPEAKER_START,
            gone: GONE,
            reconnect: RECONNECT,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limits_are_the_values_of_the_scenarios() {
        assert_eq!(HOLD, Duration::from_secs(600));
        assert_eq!(BUFFER, Duration::from_secs(5));
        assert_eq!(STATION_START, Duration::from_secs(10));
        assert_eq!(SPEAKER_START, Duration::from_secs(10));
        assert_eq!(RECONNECT, Duration::from_secs(20));
        assert_eq!(SEARCH, Duration::from_secs(5));
        assert_eq!(GONE, Duration::from_secs(30));
        assert_eq!(NOTICE, Duration::from_secs(4));
        assert_eq!(SYNC, Duration::from_secs(1));
        assert_eq!(Limits::default().reconnect, RECONNECT);
    }
}
