//! One attempt to start a stream on a renderer (see `docs/play-flow-proposal.md`): reset, the
//! address, the load wait, then `Play` and the watch. It says which of three ways it failed.

use std::time::Duration;

use tokio::time::Instant;

use super::control::{AvTransport, CALL, ControlError, StreamMeta};
use super::error::DescriptionError;
use super::state::TransportState;
use super::wait::{Limits, Outcome, Wanted, Watch};
use crate::budget::Budget;
use crate::stream::wavrelay::Meter;

/// How an attempt failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The renderer never took the stream.
    Stuck,
    /// The renderer took the stream and did not play it.
    Refused,
    /// The renderer did not answer its state reads: it may be restarting. Trying again at once
    /// would meet the same silence; the caller waits until it answers.
    Unreachable,
    /// The renderer answered with a fault.
    Error(ControlError),
}

impl From<Failure> for ControlError {
    fn from(failure: Failure) -> ControlError {
        match failure {
            Failure::Stuck => ControlError::Stuck,
            Failure::Refused => ControlError::Refused,
            Failure::Unreachable => ControlError::Transport(DescriptionError::Timeout),
            Failure::Error(error) => error,
        }
    }
}

/// How long a renderer may take to stop and to load.
const LOAD: Duration = Duration::from_secs(1);
/// How long a renderer may take to ask for the relay's stream after `Play`.
const REQUEST: Duration = Duration::from_secs(3);
/// How long a renderer may take to play a direct stream: it fetches the station itself.
const DIRECT: Duration = Duration::from_secs(8);
/// How long it may stay stopped after `Play`: some say `STOPPED` for a moment first.
const STOPPED_FOR: Duration = Duration::from_secs(1);
/// How long it may take to play after it asked for the stream.
const AFTER_REQUEST: Duration = Duration::from_secs(4);
/// How many times `Play` is sent in one attempt.
const PLAYS: u32 = 3;

fn unreachable() -> Failure {
    Failure::Unreachable
}

/// Starts `url` on the renderer. With a `relay` meter the renderer's connection to the relay is
/// watched; without, the stream is a direct one.
pub(crate) async fn attempt(
    transport: &AvTransport,
    url: &str,
    meta: &StreamMeta<'_>,
    relay: Option<Meter>,
    budget: Budget,
) -> Result<(), Failure> {
    // The watch starts here, not at `Play`: a renderer may fetch the stream as soon as it has the
    // address, to look at it, and that request counts.
    let mut watch = relay.map(Watch::from_now);
    // Reset, and the address; a busy renderer is reset once more
    let mut busy_again = true;
    loop {
        reset(transport, budget).await;
        match transport
            .set_stream_meta_within(url, meta, budget.cap(CALL))
            .await
        {
            Ok(()) => break,
            Err(error) if error.is_busy() && busy_again => busy_again = false,
            Err(error) => return Err(Failure::Error(error)),
        }
    }
    match transport
        .wait_for(Wanted::Loaded, &Limits::cap(budget, LOAD), None, budget)
        .await
    {
        // started by itself: no `Play` is sent
        Outcome::Reached(TransportState::Playing) => return Ok(()),
        Outcome::Unreachable => return Err(unreachable()),
        // loaded, or its second passed: `Play` is sent anyway
        _ => {}
    }
    let after_play = Limits {
        stuck_at: Instant::now() + if watch.is_some() { REQUEST } else { DIRECT },
        stopped_for: Some(STOPPED_FOR),
        after_request: Some(AFTER_REQUEST),
    };
    for sent in 1..=PLAYS {
        match transport.play_within(budget.cap(CALL)).await {
            Ok(()) => {}
            // some renderers answer Play only once they play: go on reading the state
            Err(error) if error.is_timeout() => {}
            Err(error) if error.is_busy() && sent < PLAYS => {
                transport
                    .wait_for(Wanted::Loaded, &Limits::cap(budget, LOAD), None, budget)
                    .await;
                continue;
            }
            Err(error) => return Err(Failure::Error(error)),
        }
        match transport
            .wait_for(Wanted::Playing, &after_play, watch.as_mut(), budget)
            .await
        {
            Outcome::Reached(_) => return Ok(()),
            Outcome::Stopped => {}
            Outcome::Refused => return Err(Failure::Refused),
            Outcome::Stuck => return Err(Failure::Stuck),
            Outcome::Unreachable => return Err(unreachable()),
        }
    }
    // `Play` was sent three times, and the renderer stopped each time
    Err(Failure::Refused)
}

/// Stops a busy renderer and waits until it is idle; forgets a queued next address.
async fn reset(transport: &AvTransport, budget: Budget) {
    if let Ok(state) = transport.state_within(budget.cap(CALL)).await
        && !state.is_idle()
    {
        tracing::debug!(%state, "the renderer is busy: stopping it");
        let _ = transport.stop_within(budget.cap(CALL)).await;
        transport
            .wait_for(Wanted::Idle, &Limits::cap(budget, LOAD), None, budget)
            .await;
    }
    transport.clear_next(budget.cap(CALL)).await;
}

/// An attempt, and one more after a renderer that was stuck or answered with a fault, while at
/// least 5 s are left. A renderer that could not be reached is not tried again here: it is
/// given back at once, so that the caller can wait for it to answer. An automatic start calls this with `tries` of 3, each with a new budget.
pub(crate) async fn attempt_with_retry(
    transport: &AvTransport,
    url: &str,
    meta: &StreamMeta<'_>,
    relay: Option<Meter>,
    budget: Budget,
    mut tries: u32,
) -> Result<(), Failure> {
    loop {
        let result = attempt(transport, url, meta, relay.clone(), budget).await;
        tries = tries.saturating_sub(1);
        match result {
            Err(failure @ (Failure::Stuck | Failure::Error(_)))
                if tries > 0 && budget.room_for_an_attempt() =>
            {
                tracing::info!(?failure, left = ?budget.left(), "the renderer did not take the stream: trying again");
            }
            Err(failure) => {
                tracing::warn!(?failure, left = ?budget.left(), "the renderer did not start the stream");
                return Err(failure);
            }
            ok => return ok,
        }
    }
}
