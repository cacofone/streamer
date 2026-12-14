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
    /// How full the buffer of the station is. Read again by [`Player::sync_meters`].
    buffer: Option<LiveStatus>,
    /// The song that is heard, from the session. Read again by [`Player::sync_meters`], because
    /// a song changes at a moment of its own.
    track: Option<TrackInfo>,
    /// A check of streams is running: (done, total).
    checking: Option<(usize, usize)>,
    /// The stream the renderer is played to, kept for as long as it plays. Every station goes
    /// through it, so the renderer's own report never says which one is heard.
    session: Option<Arc<PcmSession>>,
    /// Whether the station that plays was given to the renderer to play by itself (Direct).
    direct: bool,
    /// What happened, for the front end to show; taken by [`Player::take_events`].
    events: Vec<Event>,
    /// Set when the renderer's state should be read again at once.
    refresh_wanted: bool,
    /// A read of the renderer's state is under way: another is not started meanwhile.
    refresh_in_flight: bool,
    /// The configuration file, which keeps the renderer and the station that were used last.
    config_path: Option<PathBuf>,
    /// A renderer that was asked for by name or uuid.
    device_hint: Option<String>,
    /// The renderer that the configuration file holds (the one that was used last).
    saved: Option<SavedRenderer>,
    /// When a search last started, for the one that runs now and then in the background.
    last_scan: Instant,
    /// The station that the configuration file holds (the one started last).
    saved_station: Option<SavedStation>,
    /// The address of the station to start when the renderer's state is first known, if it is
    /// not playing anything then: the one that was started last.
    autostart: Option<(String, SavedState)>,
    /// The address of the station that was started last from here.
    last_started: Option<String>,
    /// The address of the station that was picked in the list and not started yet.
    picked: Option<String>,
    /// What that station was doing last, as far as this program knows.
    station_state: SavedState,
    /// What each renderer is found to take: the best format, and whether it plays `https`.
    format_caps: FormatCaps,
    /// One change at a time (R14): while a station starts or a switch is under way, no other
    /// station is started and no other speaker is chosen. Off, the newest ask wins.
    one_change_at_a_time: bool,
    /// The pause that keeps the buffer, and the move of the stream (see `with_fifo_pause`).
    fifo_pause: bool,
    /// R17: a failed start empties the line of what failed (see [`Player::with_failure_lines`]).
    failure_lines: bool,
    /// The uuids of the speakers that were not found for `GONE` or that failed (K1, K7, E3): they
    /// stay in the list, marked, while the server runs.
    not_found: std::collections::HashSet<String>,
    /// When each speaker that the last scan did not find was first missed.
    missing_since: std::collections::HashMap<String, Instant>,
    /// The speakers that were active and went away or failed: a search that finds one again does
    /// not make it active by itself (K2); the user loads it.
    lost: std::collections::HashSet<String>,
    /// The addresses of the stations that failed to start or stopped sending, since the server
    /// started: marked *down* in the list until one of them plays (A7, E1).
    down: std::collections::HashSet<String>,
    /// The uuids of the speakers that refused a volume or mute change while they were stopped:
    /// the controls are greyed out for them until they play (V2).
    volume_locked: std::collections::HashSet<String>,
    /// A speaker was loaded and has not answered yet, with the uuid of the speaker that was
    /// active before: if it does not answer, the old one stays active (B8).
    pending_load: Option<Option<String>>,
    limits: crate::limits::Limits,
    /// Why the state is Paused.
    pause: Option<PauseReason>,
    /// The buffer of the station while no speaker is fed from it.
    kept: Option<Arc<crate::stream::live::Live>>,
    /// Since when no speaker has been fed.
    hold_since: Option<Instant>,
    /// Commands the player asks for by itself, handed out by [`Player::admit`].
    deferred: Vec<Command>,
    /// How many reads in a row say that the speaker does not play our stream.
    unfed_reads: u8,
    /// Since when the speaker has not answered.
    read_failing_since: Option<Instant>,
    /// The stream is being moved to a speaker.
    moving: bool,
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
            buffer: None,
            track: None,
            checking: None,
            session: None,
            direct: false,
            events: Vec::new(),
            refresh_wanted: false,
            refresh_in_flight: false,
            config_path: None,
            device_hint,
            saved: None,
            last_scan: Instant::now(),
            saved_station: None,
            autostart: None,
            last_started: None,
            picked: None,
            station_state: SavedState::Playing,
            format_caps: FormatCaps::new(),
            one_change_at_a_time: false,
            fifo_pause: false,
            failure_lines: false,
            not_found: std::collections::HashSet::new(),
            missing_since: std::collections::HashMap::new(),
            lost: std::collections::HashSet::new(),
            down: std::collections::HashSet::new(),
            volume_locked: std::collections::HashSet::new(),
            pending_load: None,
            limits: crate::limits::Limits::default(),
            pause: None,
            kept: None,
            hold_since: None,
            deferred: Vec::new(),
            unfed_reads: 0,
            read_failing_since: None,
            moving: false,
        }
    }

    /// Turns on R17: a start that fails empties the line of what failed. A station that does not
    /// answer is no longer the current station; a speaker that does not answer is no longer the
    /// active speaker; a speaker that refuses the stream clears nothing.
    pub fn with_failure_lines(mut self) -> Player {
        self.failure_lines = true;
        self
    }

    /// Turns on one change at a time (R14): while a station starts or a switch is under way, a
    /// press on another station or speaker only says so, and pause is inactive.
    pub fn with_one_change_at_a_time(mut self) -> Player {
        self.one_change_at_a_time = true;
        self
    }

    /// Tells the player where the configuration file is: what is learned about the renderer and
    /// the station in use is written there by [`Player::save_config`].
    pub fn with_config_path(mut self, path: Option<PathBuf>) -> Player {
        self.config_path = path;
        self
    }
}
