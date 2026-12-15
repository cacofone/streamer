//! `wait_for`: the one way to wait for a renderer (see `docs/play-flow-proposal.md`).
//!
//! It reads the transport state every 0.3 s and, on the relay, watches the renderer's connection
//! to the stream. Nothing sleeps for a fixed time: every wait ends as soon as the renderer is in
//! the state that is wanted, or at its limit, or when the budget runs out.

use std::time::Duration;

use tokio::time::{Instant, sleep};

use super::control::{AvTransport, CALL};
use super::state::TransportState;
use crate::budget::Budget;
use crate::stream::wavrelay::Meter;

/// How often the state is read: some cheap renderers slow down when asked more often.
const POLL: Duration = Duration::from_millis(300);
/// How long without a connection counts as a hang-up: a renderer that probes first closes one
/// and opens the next at once.
const HANG_UP: Duration = Duration::from_secs(1);
/// Failed reads in a row that make a renderer unreachable.
const FAILED_READS: u32 = 3;

/// The renderer's connection to the relay, from the first `Play` of an attempt on.
pub(crate) struct Watch {
    meter: Meter,
    before: u64,
    asked_at: Option<Instant>,
    closed_at: Option<Instant>,
}

impl Watch {
    pub(crate) fn from_now(meter: Meter) -> Watch {
        let before = meter.connections();
        Watch {
            meter,
            before,
            asked_at: None,
            closed_at: None,
        }
    }

    /// Reads the meter: when the renderer first asked, and since when it holds no connection.
    fn look(&mut self) {
        if self.meter.connections() > self.before {
            self.asked_at.get_or_insert_with(Instant::now);
            if self.meter.is_connected() {
                self.closed_at = None;
            } else {
                self.closed_at.get_or_insert_with(Instant::now);
            }
        }
    }
}

/// What is waited for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wanted {
    /// `STOPPED` or `NO_MEDIA_PRESENT`.
    Idle,
    /// `Play` is among the allowed actions; or, for a renderer without them, not loading.
    Loaded,
    /// `PLAYING`.
    Playing,
}

/// When a wait gives up.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    /// `Stuck` when this passes: with a watch, only while the renderer has not asked for the
    /// stream. An instant, not a length, so that a second `Play` does not restart the clock.
    pub stuck_at: Instant,
    /// `Stopped` after this long in a stopped or paused state.
    pub stopped_for: Option<Duration>,
    /// `Refused` when not `PLAYING` this long after the renderer asked for the stream.
    pub after_request: Option<Duration>,
}

impl Limits {
    /// Only a cap, starting now: for the waits for idle and for loaded.
    pub(crate) fn cap(budget: Budget, limit: Duration) -> Limits {
        Limits {
            stuck_at: Instant::now() + budget.cap(limit),
            stopped_for: None,
            after_request: None,
        }
    }
}

/// How a wait ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    Reached(TransportState),
    Stopped,
    Stuck,
    Refused,
    Unreachable,
}

impl AvTransport {
    /// Reads the renderer until it is in the `wanted` state, or until a limit decides.
    pub(crate) async fn wait_for(
        &self,
        wanted: Wanted,
        limits: &Limits,
        mut watch: Option<&mut Watch>,
        budget: Budget,
    ) -> Outcome {
        let mut failed_reads = 0;
        let mut stopped_since: Option<Instant> = None;
        loop {
            // A spent budget ends the start; `Stuck` leads there, as no attempt fits any more.
            if budget.is_spent() {
                return Outcome::Stuck;
            }
            let state = match self.state_within(budget.cap(CALL)).await {
                Ok(state) => {
                    failed_reads = 0;
                    state
                }
                Err(error) => {
                    failed_reads += 1;
                    if failed_reads >= FAILED_READS {
                        tracing::warn!(%error, "the renderer did not answer {FAILED_READS} reads of its state");
                        return Outcome::Unreachable;
                    }
                    sleep(budget.cap(POLL)).await;
                    continue;
                }
            };
            tracing::debug!(%state, ?wanted, "waiting for the renderer");
            if self.is_met(wanted, &state, budget).await {
                return Outcome::Reached(state);
            }
            let now = Instant::now();
            if let Some(watch) = watch.as_deref_mut() {
                watch.look();
                if watch.closed_at.is_some_and(|at| now - at >= HANG_UP) {
                    return Outcome::Refused;
                }
                match (watch.asked_at, limits.after_request) {
                    (Some(asked), Some(limit)) if now - asked >= limit => return Outcome::Refused,
                    // it has the stream: the Stuck clock no longer runs
                    (Some(_), _) => {}
                    (None, _) if now >= limits.stuck_at => return Outcome::Stuck,
                    (None, _) => {}
                }
            } else if now >= limits.stuck_at {
                return Outcome::Stuck;
            }
            if let Some(limit) = limits.stopped_for {
                if state.is_idle() || state == TransportState::Paused {
                    let since = *stopped_since.get_or_insert(now);
                    if now - since >= limit {
                        return Outcome::Stopped;
                    }
                } else {
                    stopped_since = None;
                }
            }
            sleep(budget.cap(POLL)).await;
        }
    }

    async fn is_met(&self, wanted: Wanted, state: &TransportState, budget: Budget) -> bool {
        match wanted {
            Wanted::Idle => state.is_idle(),
            Wanted::Playing => state.is_playing(),
            Wanted::Loaded => {
                if state.is_playing() {
                    return true; // started by itself
                }
                match self.allowed_actions(budget.cap(CALL)).await {
                    Ok(Some(actions)) => actions.iter().any(|action| action == "play"),
                    // no such action, or no answer: the state has to do
                    _ => !state.is_transitioning(),
                }
            }
        }
    }
}
