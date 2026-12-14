//! What the player tells the front end: what happened, as data. The front end writes the words.

use crate::check::Checked;
use crate::upnp::TransportState;

use super::{Already, Done, Failure, Fault, PauseReason, SwitchFailure};

/// What could not be written into the configuration file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveTarget {
    /// The renderer in use.
    Renderer,
    /// The station started last.
    Station,
}

/// Something that happened, for the front end to tell the user. See [`Event::is_problem`] for
/// which ones are failures.
#[derive(Debug)]
pub enum Event {
    /// This station plays now.
    Playing {
        /// Its name.
        station: String,
    },
    /// This station loads behind the one that plays, which goes on until it is ready.
    Loading {
        /// Its name.
        station: String,
    },
    /// The station that loaded behind the one that plays was given up: that one goes on.
    SwitchCancelled,
    /// The station started last was not started again: the renderer is on something else.
    NotStarted {
        /// Its name.
        station: String,
    },
    /// The station started last was paused then: it is shown as paused, and pause/resume starts
    /// it.
    Held {
        /// Its name.
        station: String,
    },
    /// The station with this index in the playlist is the one in use now (it started by itself):
    /// a list should show it, even when a filter would hide it.
    Selected {
        /// Its index in [`super::Player::stations`].
        index: usize,
    },
    /// Several renderers were found and none could be picked without asking: one is to be chosen.
    ChooseRenderer,
    /// A search found no renderer.
    NoRenderers,
    /// The renderers are still being looked for.
    StillSearching,
    /// The renderer that was used last is still being looked for at its saved address.
    StillLookingFor {
        /// Its name.
        name: String,
    },
    /// No renderer is chosen, so nothing can be played.
    NoRendererSelected,
    /// A search failed.
    SearchFailed(String),
    /// The renderer used last was not at its saved address: it is searched for.
    SavedRendererMissing {
        /// Its name.
        name: String,
    },
    /// The state of the renderer could not be read.
    ReadFailed(String),
    /// The renderer went idle (in this state) while a station loads behind the one that played.
    IdleWhileLoading(TransportState),
    /// A start did not work, and is tried again (the renderer may have been asleep).
    Retrying {
        /// The station.
        station: String,
    },
    /// The renderer would not play the best format: the station is started again at
    /// 16-bit/44.1 kHz.
    LowerQuality {
        /// The station.
        station: String,
    },
    /// A station could not be switched to.
    SwitchFailed {
        /// The station that was asked for.
        station: String,
        /// Why.
        failure: SwitchFailure,
    },
    /// A command worked.
    Done(Done),
    /// A command failed.
    Failed(Failure),
    /// Playback was stopped.
    Stopped,
    /// A check could not start.
    CheckFailed(String),
    /// A check is done.
    Checked {
        /// How many streams could be read.
        ok: usize,
        /// How many could not.
        failed: usize,
        /// What was found, when a single station was checked.
        detail: Option<Box<Checked>>,
        /// Whether the playlist was changed, or why it could not be written.
        saved: Result<bool, String>,
    },
    /// A check is running already.
    CheckRunning,
    /// The station asked for is in this state already: nothing was done.
    Already {
        /// Its name.
        station: String,
        /// What it is doing.
        state: Already,
    },
    /// The station that loads behind the one that plays was asked for again: the stream goes over
    /// to it now, without waiting for its buffer to fill.
    GoingOverNow {
        /// Its name.
        station: String,
    },
    /// The stream has gone over to a new station already, and the old one is played out: a new
    /// station has to wait a moment.
    HandoverUnderway,
    /// A station or a speaker was asked for while a station is starting or switching, with
    /// [`super::Player::with_one_change_at_a_time`]: nothing was done (R14).
    ChangeUnderway {
        /// The name of the station that is starting.
        station: String,
    },
    /// A paused station is being resumed already.
    AlreadyResuming,
    /// The state is Paused for this reason (with [`super::Player::with_fifo_pause`]).
    PausedBecause(PauseReason),
    /// Nothing was fed for `HOLD`: the station is closed, the buffer dropped, the state Stopped.
    HoldExpired,
    /// A direct speaker has no buffer: pause stopped it, and play starts live.
    DirectPaused,
    /// The station did not answer or stopped, with [`super::Player::with_failure_lines`]: the
    /// current station is cleared (R17, E1).
    StationFailed {
        /// Its name.
        station: String,
        /// Why.
        error: String,
    },
    /// The speaker that played a station directly did not answer for `GONE` (K1): there is no
    /// buffer, so the state is Stopped.
    SpeakerGone {
        /// Its name.
        speaker: String,
    },
    /// The computer was asleep while a station played through this program (E7).
    Slept,
    /// Stations are gone from the list for good, because the playlist file was edited (A8).
    StationsRemoved {
        /// Their names.
        names: Vec<String>,
    },
    /// A setting of the active speaker was changed while it plays or is paused, with
    /// [`super::Player::with_failure_lines`]: it takes effect at the next play (G1).
    AppliesAtNextPlay,
    /// The speaker refused a volume or mute change while it was stopped, with
    /// [`super::Player::with_failure_lines`]: its controls are greyed out until it plays (V2, N2).
    VolumeLocked {
        /// Its name.
        speaker: String,
    },
    /// The speaker did not answer, with [`super::Player::with_failure_lines`]: the active speaker
    /// is cleared (R17, E3).
    SpeakerFailed {
        /// Its name.
        speaker: String,
        /// Why.
        error: String,
    },
    /// The speaker refuses the stream, with [`super::Player::with_failure_lines`]: nothing is
    /// cleared (R17, E2).
    StreamRefused {
        /// The name of the speaker.
        speaker: String,
        /// The name of the station.
        station: String,
        /// Why.
        error: String,
    },
    /// The stream could not be moved to the speaker (B4b).
    MoveFailed {
        /// The name of the speaker.
        speaker: String,
        /// Which side failed.
        fault: Fault,
        /// Why.
        error: String,
    },
    /// The configuration file could not be written.
    SaveFailed {
        /// What was to be saved.
        what: SaveTarget,
        /// Why it failed.
        error: String,
    },
}

impl Event {
    /// Whether this is a failure, to be shown as one.
    pub fn is_problem(&self) -> bool {
        match self {
            Event::NoRenderers
            | Event::NoRendererSelected
            | Event::SearchFailed(_)
            | Event::ReadFailed(_)
            | Event::IdleWhileLoading(_)
            | Event::SwitchFailed { .. }
            | Event::MoveFailed { .. }
            | Event::StationFailed { .. }
            | Event::VolumeLocked { .. }
            | Event::SpeakerFailed { .. }
            | Event::StreamRefused { .. }
            | Event::Failed(_)
            | Event::CheckFailed(_)
            | Event::SaveFailed { .. } => true,
            Event::Checked { saved, .. } => saved.is_err(),
            _ => false,
        }
    }
}
