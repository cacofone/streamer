//! How far behind the relay the renderer plays.
//!
//! The relay knows how much audio it has sent on a connection. The renderer says how far into
//! the stream it is, in whole seconds. Their difference is the audio the renderer holds: what
//! it has taken but not yet played. It is the time between the relay doing something (such as
//! going over to another station) and the listener hearing it.
//!
//! A reading of the position is good to a second, because it is rounded down. The moment it
//! goes up by one is exact to within one poll, so only those moments are used, and the lag is
//! the median of the last few, so one late poll cannot move it.

use std::collections::VecDeque;
use std::time::Duration;

/// How many readings the median is taken over.
pub(crate) const SAMPLES: usize = 5;
/// The lag assumed until one has been measured on a renderer.
pub(crate) const DEFAULT_LAG: Duration = Duration::from_secs(8);

/// Measures the lag from pairs of (audio sent, position reported) read at the same moment.
#[derive(Debug, Default, Clone)]
pub(crate) struct LagTracker {
    samples: VecDeque<Duration>,
    last_position: Option<Duration>,
    last_known: Option<Duration>,
    /// A new connection took over from the one that played: the renderer goes on counting the
    /// old one until it begins the new one, and nothing is read until then.
    awaiting_restart: bool,
}

impl LagTracker {
    /// A tracker that has measured nothing.
    pub(crate) fn new() -> LagTracker {
        LagTracker::default()
    }

    /// Takes one pair of readings, made at the same moment.
    pub(crate) fn observe(&mut self, sent: Duration, position: Duration) {
        if self.awaiting_restart {
            // the position goes back to the start when the renderer begins the next stream
            if position.is_zero() || self.last_position.is_some_and(|last| position < last) {
                self.awaiting_restart = false;
                self.samples.clear();
            }
            self.last_position = Some(position);
            return;
        }
        match self.last_position {
            // the position went back: a new connection, or a stop and play. Start again.
            Some(last) if position < last => self.samples.clear(),
            // it went up by exactly one second: this is the start of that second
            Some(last) if position == last + Duration::from_secs(1) => {
                if self.samples.len() == SAMPLES {
                    self.samples.pop_front();
                }
                self.samples.push_back(sent.saturating_sub(position));
                self.last_known = self.lag();
            }
            _ => {}
        }
        self.last_position = Some(position);
    }

    /// Forgets the readings and where the position was: for a new connection.
    pub(crate) fn reset(&mut self) {
        self.samples.clear();
        self.last_position = None;
        self.awaiting_restart = false;
    }

    /// A connection took over from the one that played (a hand-off): nothing is measured until
    /// the position of the renderer starts again from the beginning.
    pub(crate) fn continue_after_handoff(&mut self) {
        self.samples.clear();
        self.awaiting_restart = true;
    }

    /// The median of the last readings; `None` until there is one.
    pub(crate) fn lag(&self) -> Option<Duration> {
        if self.samples.is_empty() {
            return None;
        }
        let mut sorted: Vec<Duration> = self.samples.iter().copied().collect();
        sorted.sort();
        Some(sorted[sorted.len() / 2])
    }

    /// How many readings the lag stands on.
    pub(crate) fn samples(&self) -> usize {
        self.samples.len()
    }

    /// The lag to use now: the measured one, else the last that was measured on this renderer,
    /// else [`DEFAULT_LAG`].
    pub(crate) fn lag_or_default(&self) -> Duration {
        self.lag().or(self.last_known).unwrap_or(DEFAULT_LAG)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(n: f64) -> Duration {
        Duration::from_secs_f64(n)
    }

    #[test]
    fn nothing_is_measured_until_the_position_goes_up() {
        let mut tracker = LagTracker::new();
        tracker.observe(secs(10.0), secs(2.0));
        tracker.observe(secs(10.2), secs(2.0));
        assert_eq!(tracker.lag(), None);
        assert_eq!(tracker.lag_or_default(), DEFAULT_LAG);
    }

    #[test]
    fn the_moment_the_position_goes_up_is_a_reading() {
        let mut tracker = LagTracker::new();
        tracker.observe(secs(10.0), secs(2.0));
        // the position reads 3 s when 11.1 s were sent: the renderer holds about 8.1 s
        tracker.observe(secs(11.1), secs(3.0));
        assert_eq!(tracker.lag(), Some(secs(8.1)));
    }

    #[test]
    fn a_position_that_jumps_by_more_than_a_second_is_no_reading() {
        let mut tracker = LagTracker::new();
        tracker.observe(secs(10.0), secs(2.0));
        tracker.observe(secs(12.0), secs(4.0));
        assert_eq!(tracker.lag(), None);
    }

    #[test]
    fn the_median_of_the_last_five_ignores_one_late_poll() {
        let mut tracker = LagTracker::new();
        tracker.observe(secs(8.0), secs(0.0));
        for (i, lag) in [8.0, 8.05, 8.0, 9.9, 8.05].iter().enumerate() {
            let position = i as f64 + 1.0;
            tracker.observe(secs(position + lag), secs(position));
        }
        // lags: 8.0, 8.05, 8.0, 9.9 (a late poll), 8.05
        assert_eq!(tracker.samples(), 5);
        assert_eq!(tracker.lag(), Some(secs(8.05)));
    }

    #[test]
    fn only_the_last_five_readings_count() {
        let mut tracker = LagTracker::new();
        tracker.observe(secs(0.0), secs(0.0));
        for i in 1..=8u64 {
            tracker.observe(secs(i as f64 + 3.0), Duration::from_secs(i));
        }
        assert_eq!(tracker.samples(), SAMPLES);
        assert_eq!(tracker.lag(), Some(secs(3.0)));
    }

    #[test]
    fn a_position_that_goes_back_starts_the_measuring_again_but_the_last_lag_is_kept() {
        let mut tracker = LagTracker::new();
        tracker.observe(secs(10.0), secs(2.0));
        tracker.observe(secs(11.0), secs(3.0));
        assert_eq!(tracker.lag(), Some(secs(8.0)));
        tracker.observe(secs(2.0), secs(0.0));
        assert_eq!(tracker.lag(), None);
        assert_eq!(
            tracker.lag_or_default(),
            secs(8.0),
            "the last one is used meanwhile"
        );
    }

    #[test]
    fn after_a_hand_off_nothing_is_read_until_the_position_starts_again() {
        let mut tracker = LagTracker::new();
        tracker.observe(secs(10.0), secs(2.0));
        tracker.observe(secs(11.0), secs(3.0));
        assert_eq!(tracker.lag(), Some(secs(8.0)));
        tracker.continue_after_handoff();
        // the renderer still counts the old stream while the new connection has begun
        tracker.observe(secs(0.5), secs(4.0));
        tracker.observe(secs(1.5), secs(5.0));
        assert_eq!(tracker.lag(), None, "those pairs do not belong together");
        assert_eq!(
            tracker.lag_or_default(),
            secs(8.0),
            "the last lag is used meanwhile"
        );
        // the new stream begins audibly: the position goes back, and readings count again
        tracker.observe(secs(8.2), secs(0.0));
        tracker.observe(secs(9.3), secs(1.0));
        assert_eq!(tracker.lag(), Some(secs(8.3)));
    }

    #[test]
    fn a_new_connection_forgets_where_the_position_was() {
        let mut tracker = LagTracker::new();
        tracker.observe(secs(10.0), secs(5.0));
        tracker.reset();
        tracker.observe(secs(2.0), secs(1.0));
        assert_eq!(tracker.lag(), None, "the first reading only marks a place");
    }
}
