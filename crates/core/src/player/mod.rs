//! The player: what a front end controls. It keeps the renderers that were found and the one in
//! use, the stations, what is being started on the renderer and what the renderer said last, and
//! it decides what happens when the user asks for something or when an answer comes back.
//!
//! A front end (the terminal UI, the web interface) only turns what the user does into calls
//! here, and shows the state and the [`Event`]s. Nothing in here draws or reads keys, and nothing
//! in here touches the network either: every call answers with [`Command`]s, which [`Effects`]
//! runs, and their answers come back as [`Msg`]s to [`Player::on_msg`]. That keeps all of it
//! testable without a renderer.
//!
//! The parts: the state is here. The user's actions are in `commands`, the stations in
//! `stations`, the speakers in `renderers`, the saved state in `persist` and the settings of a
//! speaker in `settings`; the clock is in `tick` and the readers of the state in `accessors`.
//! The starting and switching of stations are in `playback`, the answers in `messages`, the
//! events in `events` and the network side in `effects`.

mod accessors;
mod commands;
mod effects;
mod events;
mod hold;
mod messages;
mod persist;
mod playback;
mod renderers;
mod settings;
mod signal;
mod state;
mod stations;
#[cfg(any(test, feature = "testing"))]
mod testing;
#[cfg(test)]
mod tests;
mod tick;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::config::{SavedRenderer, SavedState, SavedStation};
use crate::formats::FormatCaps;
use crate::playlist::Station;
use crate::renderer::Renderer;
use crate::session::PcmSession;
use crate::stream::TrackInfo;
use crate::stream::live::LiveStatus;

pub use effects::Effects;
pub use effects::Input;
pub use events::{Event, SaveTarget};
pub use hold::{Fault, PauseReason};
pub use messages::{Action, Done, Failure, Msg, Playing, StartFault, SwitchFailure};
pub use playback::Handover;
pub use playback::{Already, Incoming, Playback, Switch};
pub use signal::SignalPath;
use state::{Hold, Marks, Refresh, Saved, Stream, Switches};

/// How much one step of the volume changes it.
pub const VOLUME_STEP: i16 = 1;

/// How often a search runs in the background while nothing else asks for one.
const BACKGROUND_SCAN_EVERY: Duration = Duration::from_secs(60);

/// Something to do on the network. [`Effects`] runs it and answers with a [`Msg`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Search for renderers.
    Scan,
    /// Find the renderer that was used last at the address saved for it, without searching.
    Connect(SavedRenderer),
    /// Load a station and play it.
    Play(Station),
    /// Load a station and play it as the program starts, trying again when the renderer was
    /// not ready (it may have been asleep).
    AutoPlay(Station),
    /// Start a station while another one plays: it is fetched behind the one that plays, and
    /// the stream goes over to it when it is ready.
    Switch(Station),
    /// Give up the station that is loading behind the one that plays.
    CancelSwitch,
    /// Pause.
    Pause,
    /// Give the speaker the stream again and play from what the buffer holds (the speaker had
    /// stopped, or something else played).
    ResumeBuffered,
    /// Play the current station on the active speaker from the buffer that is kept, or live when
    /// the speaker plays direct (a move of the stream).
    MoveTo(Station),
    /// Stop the speaker with this uuid, which is not the active one.
    StopSpeaker(String),
    /// Resume what is loaded.
    Resume,
    /// Stop.
    Stop,
    /// Change the volume by this much.
    Volume(i16),
    /// Mute (`true`) or unmute.
    Mute(bool),
    /// Read the state of the renderer.
    Refresh,
    /// Look at the real streams of these stations (with their numbers in the playlist) and
    /// record what is found in the playlist.
    Check(Vec<(usize, Station)>),
}

impl Command {
    /// Whether this command replaces what an automatic start that waits to try again would do:
    /// the user has started or stopped something meanwhile, so that start must not come back.
    pub fn replaces_automatic_start(&self) -> bool {
        matches!(
            self,
            Command::Play(_)
                | Command::AutoPlay(_)
                | Command::MoveTo(_)
                | Command::Switch(_)
                | Command::CancelSwitch
                | Command::Stop
        )
    }

    /// Whether this is a start that the program makes by itself, and can be taken back by
    /// [`Command::replaces_automatic_start`].
    pub fn is_automatic(&self) -> bool {
        matches!(
            self,
            Command::AutoPlay(_) | Command::Switch(_) | Command::MoveTo(_)
        )
    }
}

/// Where the player is in finding renderers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Search {
    /// The saved renderer is being waited for at its saved address (its name), before any search.
    Connecting(String),
    /// A search runs, and the renderer in use is not known before it ends.
    Scanning,
    /// A search runs after the saved renderer was reached directly: what it finds is added to
    /// the list, and the renderer in use stays as it is.
    Merging,
    /// Nothing is looked for.
    #[default]
    Idle,
}

/// What the pause button does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseAction {
    /// The renderer plays: it pauses.
    Pause,
    /// The renderer does not play: it resumes.
    Resume,
}

/// The player: the renderers, the stations, what plays, and what to do next.
pub struct Player {
    stations: Vec<Station>,
    renderers: Vec<Renderer>,
    /// Index into `renderers` of the renderer being controlled.
    active: Option<usize>,
    search: Search,
    /// What is being started on the renderer.
    playback: Playback,
    /// What the renderer said last.
    playing: Option<Playing>,
    /// A check of streams is running: (done, total).
    checking: Option<(usize, usize)>,
    /// What happened, for the front end to show; taken by [`Player::take_events`].
    events: Vec<Event>,
    /// The address of the station that was started last from here.
    last_started: Option<String>,
    /// The address of the station that was picked in the list and not started yet.
    picked: Option<String>,
    /// What that station was doing last, as far as this program knows.
    station_state: SavedState,
    /// What each renderer is found to take: the best format, and whether it plays `https`.
    format_caps: FormatCaps,
    /// A speaker was loaded and has not answered yet, with the uuid of the speaker that was
    /// active before: if it does not answer, the old one stays active (B8).
    pending_load: Option<Option<String>>,
    limits: crate::limits::Limits,
    /// Commands the player asks for by itself, handed out by [`Player::admit`].
    deferred: Vec<Command>,
    /// How the player behaves: set once by the front end.
    switches: Switches,
    /// What the configuration file holds.
    saved: Saved,
    /// What was found out about speakers and stations.
    marks: Marks,
    /// A pause and the buffer kept while no speaker is fed.
    hold: Hold,
    /// The stream the speaker is played, and what is read from it.
    stream: Stream,
    /// When the state of the renderer is read again.
    refresh: Refresh,
}

impl Player {
    /// A new player. `device_hint` picks the renderer without asking once it is found.
    pub fn new(stations: Vec<Station>, device_hint: Option<String>) -> Player {
        Player {
            stations,
            renderers: Vec::new(),
            active: None,
            search: Search::Scanning,
            playback: Playback::Idle,
            playing: None,
            checking: None,
            events: Vec::new(),
            last_started: None,
            picked: None,
            station_state: SavedState::Playing,
            format_caps: FormatCaps::new(),
            pending_load: None,
            limits: crate::limits::Limits::default(),
            deferred: Vec::new(),
            switches: Switches::default(),
            saved: Saved {
                device_hint,
                ..Saved::default()
            },
            marks: Marks::default(),
            hold: Hold::default(),
            stream: Stream::default(),
            refresh: Refresh {
                wanted: false,
                in_flight: false,
                last_scan: Instant::now(),
            },
        }
    }

    /// Turns on R17: a start that fails empties the line of what failed. A station that does not
    /// answer is no longer the current station; a speaker that does not answer is no longer the
    /// active speaker; a speaker that refuses the stream clears nothing.
    pub fn with_failure_lines(mut self) -> Player {
        self.switches.failure_lines = true;
        self
    }

    /// Turns on one change at a time (R14): while a station starts or a switch is under way, a
    /// press on another station or speaker only says so, and pause is inactive.
    pub fn with_one_change_at_a_time(mut self) -> Player {
        self.switches.one_change_at_a_time = true;
        self
    }

    /// Tells the player where the configuration file is: what is learned about the renderer and
    /// the station in use is written there by [`Player::save_config`].
    pub fn with_config_path(mut self, path: Option<PathBuf>) -> Player {
        self.saved.config_path = path;
        self
    }
}
