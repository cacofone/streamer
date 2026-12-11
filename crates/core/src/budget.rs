//! The deadline of one start: 15 s from the click to playing or to "failed", with every wait,
//! retry and lower format included (see `docs/play-flow-proposal.md`).

use std::time::Duration;

use tokio::time::Instant;

/// The deadline of one start. One value, handed to every step; each wait asks it for its share.
#[derive(Debug, Clone, Copy)]
pub struct Budget {
    deadline: Instant,
}

impl Budget {
    /// How long a start may take, from the click.
    pub const START: Duration = Duration::from_secs(15);
    /// The least time a new attempt needs on a quick renderer.
    pub const FOR_AN_ATTEMPT: Duration = Duration::from_secs(5);

    /// A budget that starts now.
    pub fn start() -> Budget {
        Budget::of(Budget::START)
    }

    /// A budget of another length, starting now.
    pub fn of(length: Duration) -> Budget {
        Budget {
            deadline: Instant::now() + length,
        }
    }

    /// The time left.
    pub fn left(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    /// `limit`, or the time left when that is less.
    pub fn cap(&self, limit: Duration) -> Duration {
        limit.min(self.left())
    }

    /// Whether the time has run out.
    pub fn is_spent(&self) -> bool {
        self.left().is_zero()
    }

    /// Whether a new attempt still fits.
    pub fn room_for_an_attempt(&self) -> bool {
        self.left() >= Budget::FOR_AN_ATTEMPT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_wait_is_cut_to_the_time_left() {
        let budget = Budget::start();
        assert_eq!(budget.cap(Duration::from_secs(1)), Duration::from_secs(1));
        tokio::time::advance(Duration::from_secs(14)).await;
        assert_eq!(budget.cap(Duration::from_secs(4)), Duration::from_secs(1));
        assert!(!budget.room_for_an_attempt());
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(budget.is_spent());
        assert_eq!(budget.cap(Duration::from_secs(1)), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn an_attempt_needs_five_seconds() {
        let budget = Budget::start();
        tokio::time::advance(Duration::from_secs(10)).await;
        assert!(budget.room_for_an_attempt());
        tokio::time::advance(Duration::from_millis(1)).await;
        assert!(!budget.room_for_an_attempt());
    }
}
