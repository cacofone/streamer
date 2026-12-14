//! The small groups of state that a [`Player`](super::Player) is made of.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use super::PauseReason;
use crate::config::{SavedRenderer, SavedState, SavedStation};
use crate::session::PcmSession;
use crate::stream::TrackInfo;
use crate::stream::live::{Live, LiveStatus};

/// What changes how the player behaves, set once by the front end.
#[derive(Default)]
pub(super) struct Switches {
    /// One change at a time (R14): while a station starts or a switch is under way, no other
    /// station is started and no other speaker is chosen. Off, the newest ask wins.
    pub(super) one_change_at_a_time: bool,
    /// The pause that keeps the buffer, and the move of the stream (see `with_fifo_pause`).
    pub(super) fifo_pause: bool,
    /// R17: a failed start empties the line of what failed (see `with_failure_lines`).
    pub(super) failure_lines: bool,
}

/// What the configuration file holds, and what asks for a speaker or a station at the start.
#[derive(Default)]
pub(super) struct Saved {
    /// The configuration file, which keeps the renderer and the station that were used last.
    pub(super) config_path: Option<PathBuf>,
    /// A renderer that was asked for by name or uuid.
    pub(super) device_hint: Option<String>,
    /// The renderer that the configuration file holds (the one that was used last).
    pub(super) renderer: Option<SavedRenderer>,
    /// The station that the configuration file holds (the one started last).
    pub(super) station: Option<SavedStation>,
    /// The address of the station to start when the renderer's state is first known, if it is
    /// not playing anything then: the one that was started last.
    pub(super) autostart: Option<(String, SavedState)>,
}

/// What the player has found out about speakers and stations, kept while the server runs.
#[derive(Default)]
pub(super) struct Marks {
    /// The uuids of the speakers that were not found for `GONE` or that failed (K1, K7, E3): they
    /// stay in the list, marked, while the server runs.
    pub(super) not_found: HashSet<String>,
    /// When each speaker that the last scan did not find was first missed.
    pub(super) missing_since: HashMap<String, Instant>,
    /// The speakers that were active and went away or failed: a search that finds one again does
    /// not make it active by itself (K2); the user loads it.
    pub(super) lost: HashSet<String>,
    /// The addresses of the stations that failed to start or stopped sending, since the server
    /// started: marked *down* in the list until one of them plays (A7, E1).
    pub(super) down: HashSet<String>,
    /// The uuids of the speakers that refused a volume or mute change while they were stopped:
    /// the controls are greyed out for them until they play (V2).
    pub(super) volume_locked: HashSet<String>,
}

/// A pause, and the buffer that is kept while no speaker is fed from it.
#[derive(Default)]
pub(super) struct Hold {
    /// Why the state is Paused.
    pub(super) pause: Option<PauseReason>,
    /// The buffer of the station while no speaker is fed from it.
    pub(super) kept: Option<Arc<Live>>,
    /// Since when no speaker has been fed.
    pub(super) since: Option<Instant>,
    /// How many reads in a row say that the speaker does not play our stream.
    pub(super) unfed_reads: u8,
    /// Since when the speaker has not answered.
    pub(super) read_failing_since: Option<Instant>,
}

/// The stream that the speaker is played, and what is read from it.
#[derive(Default)]
pub(super) struct Stream {
    /// The stream the renderer is played to, kept for as long as it plays. Every station goes
    /// through it, so the renderer's own report never says which one is heard.
    pub(super) session: Option<Arc<PcmSession>>,
    /// Whether the station that plays was given to the renderer to play by itself (Direct).
    pub(super) direct: bool,
    /// The stream is being moved to a speaker.
    pub(super) moving: bool,
    /// How full the buffer of the station is. Read again by `Player::sync_meters`.
    pub(super) buffer: Option<LiveStatus>,
    /// The song that is heard, from the session. Read again by `Player::sync_meters`, because
    /// a song changes at a moment of its own.
    pub(super) track: Option<TrackInfo>,
}

/// When the state of the renderer and the list of renderers are read again.
pub(super) struct Refresh {
    /// Set when the renderer's state should be read again at once.
    pub(super) wanted: bool,
    /// A read of the renderer's state is under way: another is not started meanwhile.
    pub(super) in_flight: bool,
    /// When a search last started, for the one that runs now and then in the background.
    pub(super) last_scan: Instant,
}
