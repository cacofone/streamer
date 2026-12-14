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
//! The parts: the state and the user's actions are here, the starting and switching of stations
//! in `playback`, the answers in `messages`, the events in `events` and the network side in
//! `effects`.

mod effects;
mod events;
mod hold;
mod messages;
mod playback;
mod signal;
#[cfg(test)]
mod tests;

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

    /// Whether the active speaker does not allow volume changes now: it refused one while it was
    /// stopped, and has not played since (V2).
    pub fn volume_locked(&self) -> bool {
        self.active_renderer()
            .is_some_and(|r| self.volume_locked.contains(&r.uuid) && !self.is_playing())
    }

    /// The station list changed, because the playlist file was edited (A8): returns the addresses
    /// of the stations that are gone for good. A station that is gone stays current while it
    /// plays or is paused; once it is stopped it is cleared (see `tick`).
    pub fn replace_stations(&mut self, stations: Vec<Station>) -> Vec<String> {
        let removed: Vec<String> = self
            .stations
            .iter()
            .filter(|old| !stations.iter().any(|s| s.url == old.url))
            .map(|old| old.url.clone())
            .collect();
        let names: Vec<String> = self
            .stations
            .iter()
            .filter(|old| removed.contains(&old.url))
            .map(|old| old.name.clone())
            .collect();
        self.stations = stations;
        self.down.retain(|url| !removed.contains(url));
        if !names.is_empty() {
            self.emit(Event::StationsRemoved { names });
        }
        removed
    }

    /// A station that is gone from the list and not playing or paused is no longer current (A8).
    fn tick_gone_station(&mut self) {
        if self.is_playing() || self.pause.is_some() || !matches!(self.playback, Playback::Idle) {
            return;
        }
        let gone = |url: &str| !self.stations.iter().any(|s| s.url == url);
        if self.picked.as_deref().is_some_and(gone) {
            self.picked = None;
        }
        if self.last_started.as_deref().is_some_and(gone) {
            self.last_started = None;
        }
    }

    /// The addresses of the stations that are marked *down*, in a stable order.
    pub fn down_urls(&self) -> Vec<String> {
        let mut urls: Vec<String> = self.down.iter().cloned().collect();
        urls.sort();
        urls
    }

    /// Whether the speaker is marked *Not found*: it did not answer for `GONE`, or failed, and
    /// has not been found since (K1, K7, B10).
    pub fn is_not_found(&self, uuid: &str) -> bool {
        self.not_found.contains(uuid)
    }

    /// Marks the speaker that is active *Not found*, and has the search run again (E3, K1).
    pub(super) fn mark_active_not_found(&mut self) {
        if let Some(uuid) = self.active_renderer().map(|r| r.uuid.clone()) {
            self.lost.insert(uuid.clone());
            self.not_found.insert(uuid);
            self.deferred.push(Command::Scan);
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

    /// Tells what the configuration file says each renderer plays at most, so that it is sent
    /// no more than that from the first station on.
    pub fn with_known_formats(
        self,
        formats: std::collections::BTreeMap<String, crate::config::SavedFormat>,
    ) -> Player {
        self.format_caps
            .seed(formats.iter().map(|(uuid, f)| crate::formats::Entry {
                uuid,
                cap: f.cap(),
                settings: f.settings(),
            }));
        self
    }

    /// What the renderers are found to take. A copy of the handle shares the same memory: the
    /// commands that start streams are given one, so that what they learn is kept here.
    pub fn format_caps(&self) -> FormatCaps {
        self.format_caps.clone()
    }

    /// The limit that was found for the renderer with this index (see [`FormatCaps::limit`]).
    pub fn format_limit(&self, index: usize) -> Option<crate::stream::pcm::OutputFormat> {
        self.renderers
            .get(index)
            .and_then(|r| self.format_caps.limit(&r.uuid))
    }

    /// What was chosen for the renderer with this index: how it is played to, and the quality.
    pub fn speaker_settings(&self, index: usize) -> crate::formats::SpeakerSettings {
        self.renderers
            .get(index)
            .map(|r| self.format_caps.settings(&r.uuid))
            .unwrap_or_default()
    }

    /// Chooses how the renderer with this index is played to, from the next station that is
    /// started on. The file is told when the player saves.
    pub fn set_playback(&mut self, index: usize, playback: crate::formats::Playback) {
        if let Some(renderer) = self.renderers.get(index) {
            let uuid = renderer.uuid.clone();
            let before = self.format_caps.settings(&uuid);
            self.format_caps.set_playback(&uuid, playback);
            self.say_applies_at_next_play(index, &uuid, before);
        }
    }

    /// A setting of the active speaker that changed while it plays or is paused takes effect at
    /// the next play, not now (G1): the user is told, and what plays is not interrupted.
    fn say_applies_at_next_play(
        &mut self,
        index: usize,
        uuid: &str,
        before: crate::formats::SpeakerSettings,
    ) {
        if self.failure_lines
            && self.active == Some(index)
            && (self.is_playing() || self.pause.is_some())
            && self.format_caps.settings(uuid) != before
        {
            self.emit(Event::AppliesAtNextPlay);
        }
    }

    /// Chooses the quality that is sent to the renderer with this index, from the next station
    /// that is started on. The file is told when the player saves.
    pub fn set_quality(&mut self, index: usize, quality: crate::formats::Quality) {
        if let Some(renderer) = self.renderers.get(index) {
            let uuid = renderer.uuid.clone();
            let before = self.format_caps.settings(&uuid);
            self.format_caps.set_quality(&uuid, quality);
            self.say_applies_at_next_play(index, &uuid, before);
        }
    }

    /// Forgets the format that was found for the renderer with this index: the best format is
    /// tried again, and the limit found out again.
    pub fn forget_format_limit(&mut self, index: usize) {
        if let Some(renderer) = self.renderers.get(index) {
            self.format_caps.forget_limit(&renderer.uuid);
        }
    }

    /// Tells the player about the renderer that was used last (from the configuration file).
    /// Unless a renderer was asked for by name, it is looked for at its saved address first,
    /// which takes a moment where a search takes seconds.
    pub fn with_saved_renderer(mut self, saved: Option<SavedRenderer>) -> Player {
        if self.device_hint.is_none()
            && let Some(saved) = &saved
        {
            self.search = Search::Connecting(saved.name.clone());
        }
        self.saved = saved;
        self
    }

    /// Tells the player about the station that was started last (from the configuration file).
    /// With `start` it is started again, once the renderer's state is first known and shows that
    /// it is not playing something else.
    pub fn with_saved_station(mut self, saved: Option<SavedStation>, start: bool) -> Player {
        if start {
            self.autostart = saved.as_ref().map(|s| (s.url.clone(), s.state));
        } else if let Some(saved) = &saved {
            // nothing is started, but the station is shown as the current one, stopped: Play
            // starts it (S2a); a station that is no longer in the playlist is not shown (S2b)
            self.picked = Some(saved.url.clone());
        }
        self.saved_station = saved;
        self
    }

    /// What to do first: find the saved renderer, or else search.
    pub fn first_command(&self) -> Command {
        match (&self.search, &self.saved) {
            (Search::Connecting(_), Some(saved)) => Command::Connect(saved.clone()),
            _ => Command::Scan,
        }
    }

    // ---- what the front end shows ----

    /// The stations of the playlist, with what checks have found.
    pub fn stations(&self) -> &[Station] {
        &self.stations
    }

    /// The renderers that were found.
    pub fn renderers(&self) -> &[Renderer] {
        &self.renderers
    }

    /// The index in [`Player::renderers`] of the renderer being controlled.
    pub fn active(&self) -> Option<usize> {
        self.active
    }

    /// The renderer being controlled.
    pub fn active_renderer(&self) -> Option<&Renderer> {
        self.active.and_then(|i| self.renderers.get(i))
    }

    /// Where the player is in finding renderers.
    pub fn search(&self) -> &Search {
        &self.search
    }

    /// Whether a search for renderers is running now.
    pub fn is_searching(&self) -> bool {
        self.search != Search::Idle
    }

    /// What is being started on the renderer.
    pub fn playback(&self) -> &Playback {
        &self.playback
    }

    /// What the renderer is doing, as it was read last (with the station that this program put
    /// in its stream).
    pub fn playing(&self) -> Option<&Playing> {
        self.playing.as_ref()
    }

    /// How full the buffer of the station is, as of the last [`Player::sync_meters`].
    pub fn buffer(&self) -> Option<&LiveStatus> {
        self.buffer.as_ref()
    }

    /// The song from the stream of this program, as of the last [`Player::sync_meters`]. See
    /// [`Player::current_track`] for the song to show.
    pub fn track(&self) -> Option<&TrackInfo> {
        self.track.as_ref()
    }

    /// The stream the renderer is played to, while one plays.
    pub fn session(&self) -> Option<&Arc<PcmSession>> {
        self.session.as_ref()
    }

    /// A check of streams that is running: how many are done, of how many.
    pub fn checking(&self) -> Option<(usize, usize)> {
        self.checking
    }

    /// The address of the station that was started last from here.
    pub fn last_started(&self) -> Option<&str> {
        self.last_started.as_deref()
    }

    /// Whether the renderer is muted, as it was read last.
    pub fn is_muted(&self) -> bool {
        self.playing.as_ref().and_then(|p| p.muted).unwrap_or(false)
    }

    /// What happened since the last call, oldest first, for the front end to show.
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    pub(crate) fn emit(&mut self, event: Event) {
        self.events.push(event);
    }

    // ---- what the user does ----

    /// Starts this station, unless it is on already; while it loads behind the one that plays, a
    /// second ask goes over to it without waiting for its buffer to fill.
    pub fn play(&mut self, station: &Station) -> Vec<Command> {
        let station = station.clone();
        self.with_renderer(|player| player.play_now(station))
    }

    /// Starts the station with this index in [`Player::stations`].
    pub fn play_index(&mut self, index: usize) -> Vec<Command> {
        match self.stations.get(index).cloned() {
            Some(station) => self.play(&station),
            None => Vec::new(),
        }
    }

    fn play_now(&mut self, station: Station) -> Vec<Command> {
        // the station that is already playing (or starting, or being resumed) is not started
        // again: the user is told, and nothing happens
        if let Some(state) = self.already(&station) {
            // without one change at a time, the station that loads behind the one that plays: a
            // second ask does not wait for its buffer to fill
            if !self.one_change_at_a_time
                && state == Already::Starting
                && let Playback::Switching(Switch {
                    incoming,
                    handover: None,
                    ..
                }) = &self.playback
                && let Some(live) = &incoming.live
            {
                live.release();
                self.emit(Event::GoingOverNow {
                    station: station.name,
                });
                return Vec::new();
            }
            self.emit(Event::Already {
                station: station.name,
                state,
            });
            return Vec::new();
        }
        if self.one_change_at_a_time {
            // one change at a time: while a station starts or a switch is under way, no other
            // station is started
            if self.say_change_underway() {
                return Vec::new();
            }
        } else if self.plays_in().is_some() {
            // the stream has gone over already: the old station is only played out
            self.emit(Event::HandoverUnderway);
            return Vec::new();
        }
        vec![self.start(station)]
    }

    /// The name of the station that is starting or switched to, while that is under way.
    fn change_underway(&self) -> Option<String> {
        match &self.playback {
            Playback::Starting { name, .. } => Some(name.clone()),
            Playback::Switching(switch) => Some(switch.incoming.name.clone()),
            _ => None,
        }
    }

    /// Tells that a change is under way, when it is: returns whether it was.
    fn say_change_underway(&mut self) -> bool {
        let Some(station) = self.change_underway() else {
            return false;
        };
        self.emit(Event::ChangeUnderway { station });
        true
    }

    /// Pauses what plays and resumes what is paused. A station that was left paused when the
    /// program was left last is started, from live.
    pub fn pause_or_resume(&mut self) -> Vec<Command> {
        if self.fifo_pause {
            if self.pause.is_some() {
                return self.with_renderer(|player| player.resume_paused());
            }
            if let Some(commands) = self.pause_feeding() {
                return commands;
            }
        }
        // no station is shown, but one is picked: play starts it
        if let Some(station) = self.picked_station().cloned() {
            return self.with_renderer(|player| vec![player.start(station)]);
        }
        if let Playback::Held(url) = &self.playback
            && let Some(station) = self.stations.iter().find(|s| s.url == *url).cloned()
        {
            return self.with_renderer(|player| vec![player.start(station)]);
        }
        // After a stop nothing is loaded that could be resumed: the stream that was playing is
        // gone, and the renderer still holds its address. The station is started again, from live.
        if self.station_state == SavedState::Stopped
            && !self.is_playing()
            && !matches!(self.playback, Playback::Starting { .. })
            && let Some(station) = self.stopped_station()
        {
            return self.with_renderer(|player| vec![player.start(station)]);
        }
        match self.playback {
            // nothing to pause or resume yet
            Playback::Starting { .. } => return Vec::new(),
            // not while a switch is under way (R14)
            Playback::Switching(_) if self.one_change_at_a_time => return Vec::new(),
            Playback::Resuming => {
                // a second resume would start the stream again while it is starting again
                self.emit(Event::AlreadyResuming);
                return Vec::new();
            }
            _ => {}
        }
        let command = match self.pause_action() {
            PauseAction::Pause => Command::Pause,
            PauseAction::Resume => Command::Resume,
        };
        self.with_renderer(|player| {
            if command == Command::Resume && !matches!(player.playback, Playback::Switching(_)) {
                player.playback = Playback::Resuming;
            }
            vec![command]
        })
    }

    /// The station that was stopped, if it is still in the playlist: the one started last, or else
    /// the one that the configuration file holds.
    fn stopped_station(&self) -> Option<Station> {
        let url = self
            .last_started
            .as_deref()
            .or_else(|| self.saved_station.as_ref().map(|s| s.url.as_str()))?;
        self.stations.iter().find(|s| s.url == url).cloned()
    }

    /// What [`Player::pause_or_resume`] does now.
    pub fn pause_action(&self) -> PauseAction {
        if self.is_playing() {
            PauseAction::Pause
        } else {
            PauseAction::Resume
        }
    }

    /// Stops.
    pub fn stop(&mut self) -> Vec<Command> {
        self.with_renderer(|player| {
            if player.fifo_pause {
                // Stop closes the station and drops the buffer; a move that is under way is over
                if player.moving && matches!(player.playback, Playback::Starting { .. }) {
                    player.playback = Playback::Idle;
                }
                player.clear_hold();
            }
            vec![Command::Stop]
        })
    }

    /// Turns the volume up by one step.
    pub fn volume_up(&mut self) -> Vec<Command> {
        self.change_volume(VOLUME_STEP)
    }

    /// Turns the volume down by one step.
    pub fn volume_down(&mut self) -> Vec<Command> {
        self.change_volume(-VOLUME_STEP)
    }

    /// A change of the volume: it un-mutes first (V3), with `with_failure_lines`.
    fn change_volume(&mut self, step: i16) -> Vec<Command> {
        let unmute = self.failure_lines && self.is_muted();
        self.with_renderer(|_| {
            let mut commands = Vec::new();
            if unmute {
                commands.push(Command::Mute(false));
            }
            commands.push(Command::Volume(step));
            commands
        })
    }

    /// Mutes the renderer, or unmutes it when it is muted.
    pub fn toggle_mute(&mut self) -> Vec<Command> {
        let muted = self.is_muted();
        self.with_renderer(|_| vec![Command::Mute(!muted)])
    }

    /// Gives up the station that loads behind the one that plays, which goes on. Nothing happens
    /// when no station loads behind it.
    pub fn cancel_switch(&mut self) -> Vec<Command> {
        if !self.is_tuning() {
            return Vec::new();
        }
        self.playback = Playback::Idle;
        self.emit(Event::SwitchCancelled);
        vec![Command::CancelSwitch]
    }

    /// Checks the streams of the stations with these indices in [`Player::stations`], and
    /// records what is found in the playlist.
    pub fn check(&mut self, indices: &[usize]) -> Vec<Command> {
        if self.checking.is_some() {
            self.emit(Event::CheckRunning);
            return Vec::new();
        }
        let stations: Vec<(usize, Station)> = indices
            .iter()
            .filter_map(|&i| self.stations.get(i).map(|s| (i + 1, s.clone())))
            .collect();
        if stations.is_empty() {
            return Vec::new();
        }
        self.checking = Some((0, stations.len()));
        vec![Command::Check(stations)]
    }

    /// Checks the streams of every station.
    pub fn check_all(&mut self) -> Vec<Command> {
        let all: Vec<usize> = (0..self.stations.len()).collect();
        self.check(&all)
    }

    /// Searches for renderers again, from scratch.
    pub fn search_again(&mut self) -> Vec<Command> {
        self.search = Search::Scanning;
        vec![Command::Scan]
    }

    /// The renderers are about to be chosen from: they are listed as they are known, and one more
    /// search runs meanwhile, which adds to the list. Says so when there are none to choose from.
    pub fn list_renderers(&mut self) -> Vec<Command> {
        if self.renderers.is_empty() {
            self.emit(if self.search == Search::Idle {
                Event::NoRenderers
            } else {
                Event::StillSearching
            });
            return Vec::new();
        }
        self.search_in_background(true)
    }

    /// Picks the station with this index: it is shown in the player, and play starts it. A pick
    /// is held until a station starts.
    pub fn pick_index(&mut self, index: usize) {
        if let Some(station) = self.stations.get(index) {
            self.picked = Some(station.url.clone());
        }
    }

    /// The address of the station that is picked, for the list to mark it.
    pub fn picked_url(&self) -> Option<&str> {
        self.picked.as_deref()
    }

    /// The picked station, when the player shows no station of the renderer in its place: nothing
    /// is loading, and the renderer is stopped or not read yet.
    pub fn picked_station(&self) -> Option<&Station> {
        if self.starting_name().is_some()
            || self.playing.as_ref().is_some_and(|p| !p.state.is_idle())
        {
            return None;
        }
        let url = self.picked.as_deref()?;
        self.stations.iter().find(|s| s.url == url)
    }

    /// Controls the renderer with this index in [`Player::renderers`] from now on.
    pub fn choose_renderer(&mut self, index: usize) -> Vec<Command> {
        if index >= self.renderers.len() {
            return Vec::new();
        }
        // the user loads a speaker: it may be found again without being lost (K2)
        if let Some(renderer) = self.renderers.get(index) {
            self.lost.remove(&renderer.uuid);
        }
        if self.one_change_at_a_time && self.active != Some(index) && self.say_change_underway() {
            return Vec::new();
        }
        if self.fifo_pause
            && self.active != Some(index)
            && let Some(commands) = self.move_to_speaker(index)
        {
            return commands;
        }
        if self.active != Some(index) {
            if self.failure_lines {
                self.pending_load = Some(self.active_renderer().map(|r| r.uuid.clone()));
            }
            self.active = Some(index);
            self.read_failing_since = None;
            self.playing = None;
            self.session = None;
            // what was being started belonged to the renderer that was left; a station left
            // paused is shown on the new one as well
            if !matches!(self.playback, Playback::Held(_)) {
                self.playback = Playback::Idle;
            }
        }
        vec![Command::Refresh]
    }

    /// Runs `commands` only when a renderer is chosen; otherwise says why nothing happens.
    fn with_renderer(
        &mut self,
        commands: impl FnOnce(&mut Player) -> Vec<Command>,
    ) -> Vec<Command> {
        if self.active_renderer().is_none() {
            let event = match &self.search {
                Search::Idle => Event::NoRendererSelected,
                // the speaker that was used last is still being looked for
                Search::Connecting(name) => Event::StillLookingFor { name: name.clone() },
                _ => Event::StillSearching,
            };
            self.emit(event);
            return Vec::new();
        }
        commands(self)
    }

    // ---- what the loop does ----

    /// Decides which of the commands that are due are run: a station that went over by itself
    /// is read from the renderer at once, and a read that is under way is not asked for again.
    pub fn admit(&mut self, mut commands: Vec<Command>) -> Vec<Command> {
        commands.append(&mut self.deferred);
        if std::mem::take(&mut self.refresh_wanted) {
            commands.push(Command::Refresh);
        }
        commands.retain(|command| {
            if *command != Command::Refresh {
                return true;
            }
            !std::mem::replace(&mut self.refresh_in_flight, true)
        });
        commands
    }

    /// The computer was asleep (E7). A station that went through this program is stopped, with the
    /// speaker and the station kept: Play is a fresh start. A direct speaker plays on by itself
    /// and shows what it reports.
    pub fn woke_up(&mut self) -> Vec<Command> {
        if !self.failure_lines || self.session.is_none() {
            return Vec::new();
        }
        self.clear_hold();
        self.session = None;
        self.station_state = SavedState::Stopped;
        if let Some(p) = self.playing.as_mut() {
            p.state = crate::upnp::TransportState::Stopped;
        }
        self.emit(Event::Slept);
        vec![Command::Stop]
    }

    /// Moves time on: a station whose hand-over time has come is shown as the one that plays.
    /// Call it often (ten times a second) while [`Player::plays_in`] is some.
    pub fn tick(&mut self) {
        if self.fifo_pause {
            self.tick_hold();
        }
        if self.failure_lines {
            self.tick_station_silent();
            self.tick_gone_station();
        }
        if self.plays_in().is_some_and(|left| left.is_zero()) {
            self.flush_handover("timer");
        }
    }

    /// Reads the state of the buffers and the song again, before they are shown: the buffer fills
    /// and drains all the time.
    pub fn sync_meters(&mut self) {
        let loading = match &self.playback {
            Playback::Starting { loading, .. } => loading.as_ref(),
            _ => None,
        };
        self.buffer = self
            .session
            .as_ref()
            .map(|session| session.status())
            .or_else(|| loading.map(|live| live.status()));
        if let Playback::Switching(switch) = &mut self.playback {
            let incoming = &mut switch.incoming;
            incoming.buffer = incoming.live.as_ref().map(|live| live.status());
        }
        // While a station loads behind the one that plays, and until it is heard, the song of the
        // old one stays. The song is read from the relay's timeline, which runs ahead of the
        // clock when the renderer takes a new connection's first seconds at once, so it would
        // clear the song before the station changes.
        if !matches!(self.playback, Playback::Switching(_)) {
            self.track = self.session.as_ref().and_then(|session| session.track());
        }
    }

    /// Writes the renderer and the station in use into the configuration file, when they are not
    /// what it says already, so that the next start finds them without a search. A failure is
    /// told as an [`Event::SaveFailed`].
    pub fn save_config(&mut self) {
        let Some(path) = self.config_path.clone() else {
            return;
        };
        for (uuid, format, settings) in self.format_caps.take_changed() {
            let saved = crate::config::SavedFormat::of(format, settings);
            if let Err(error) = crate::config::save_format(&path, &uuid, &saved) {
                tracing::debug!(%error, "the configuration could not be written");
                self.emit(Event::SaveFailed {
                    what: SaveTarget::Renderer,
                    error: error.to_string(),
                });
            }
        }
        if let Some(saved) = self.renderer_to_save()
            && let Err(error) = crate::config::save_renderer(&path, &saved)
        {
            tracing::debug!(%error, "the configuration could not be written");
            self.emit(Event::SaveFailed {
                what: SaveTarget::Renderer,
                error: error.to_string(),
            });
        }
        if let Some(saved) = self.station_to_save()
            && let Err(error) = crate::config::save_station(&path, &saved)
        {
            tracing::debug!(%error, "the configuration could not be written");
            self.emit(Event::SaveFailed {
                what: SaveTarget::Station,
                error: error.to_string(),
            });
        }
    }

    /// The station to write into the configuration file: the one that was started last, and what
    /// it is doing, when the file does not say so. Asking again gives `None` until another
    /// station is started.
    pub fn station_to_save(&mut self) -> Option<SavedStation> {
        let url = self.last_started.as_ref()?;
        let name = self
            .stations
            .iter()
            .find(|s| &s.url == url)
            .map_or_else(|| url.clone(), |s| s.name.clone());
        let saved = SavedStation {
            name,
            url: url.clone(),
            state: self.station_state,
        };
        if self.saved_station.as_ref() == Some(&saved) {
            return None;
        }
        self.saved_station = Some(saved.clone());
        Some(saved)
    }

    /// The renderer to write into the configuration file, when the one in use is not what the
    /// file says. Asking again gives `None` until the renderer changes.
    pub fn renderer_to_save(&mut self) -> Option<SavedRenderer> {
        let active = self.active_renderer()?;
        let now = SavedRenderer {
            name: active.name.clone(),
            uuid: active.uuid.clone(),
            location: active.location.clone(),
        };
        if self.saved.as_ref() == Some(&now) {
            return None;
        }
        self.saved = Some(now.clone());
        Some(now)
    }

    /// Whether the renderers are due to be looked for again in the background, and if so, marks
    /// the search as running. It adds to the list and takes nothing away, so renderers that were
    /// found stay known.
    pub fn background_scan_due(&mut self) -> bool {
        !self.search_in_background(false).is_empty()
    }

    /// A search in the background, unless one runs. `now` is for the user's ask; without it the
    /// search waits for its time.
    fn search_in_background(&mut self, now: bool) -> Vec<Command> {
        let waiting = !now && self.last_scan.elapsed() < BACKGROUND_SCAN_EVERY;
        if self.active.is_none() || self.search != Search::Idle || waiting {
            return Vec::new();
        }
        self.search = Search::Merging;
        self.last_scan = Instant::now();
        vec![Command::Scan]
    }

    /// The renderer to use without asking: the one asked for by name, or the only one.
    fn choose_without_asking(&self) -> Option<usize> {
        let index = if let Some(hint) = &self.device_hint {
            self.renderers.iter().position(|r| r.matches(hint))
        } else if self.failure_lines {
            // the server never decides for the user (R10): a lone speaker only appears in the list
            None
        } else {
            (self.renderers.len() == 1).then_some(0)
        };
        // a speaker that was active and went away is not made active again by itself (K2)
        index.filter(|&i| !self.lost.contains(&self.renderers[i].uuid))
    }
}

/// Ways into the state of a [`Player`] that only tests of front ends need, to show a state
/// without going through the network. Not for anything else.
#[cfg(any(test, feature = "testing"))]
#[allow(missing_docs)]
impl Player {
    pub fn playing_mut(&mut self) -> &mut Option<Playing> {
        &mut self.playing
    }
    pub fn track_mut(&mut self) -> &mut Option<TrackInfo> {
        &mut self.track
    }
    pub fn buffer_mut(&mut self) -> &mut Option<LiveStatus> {
        &mut self.buffer
    }
    pub fn session_mut(&mut self) -> &mut Option<Arc<PcmSession>> {
        &mut self.session
    }
    pub fn search_mut(&mut self) -> &mut Search {
        &mut self.search
    }
    pub fn renderers_mut(&mut self) -> &mut Vec<Renderer> {
        &mut self.renderers
    }
    pub fn active_mut(&mut self) -> &mut Option<usize> {
        &mut self.active
    }
    pub fn checking_mut(&mut self) -> &mut Option<(usize, usize)> {
        &mut self.checking
    }
    pub fn stations_mut(&mut self) -> &mut Vec<Station> {
        &mut self.stations
    }
    pub fn playback_mut(&mut self) -> &mut Playback {
        &mut self.playback
    }
    pub fn last_started_mut(&mut self) -> &mut Option<String> {
        &mut self.last_started
    }
    pub fn autostart_mut(&mut self) -> &mut Option<(String, SavedState)> {
        &mut self.autostart
    }
    pub fn refresh_wanted_mut(&mut self) -> &mut bool {
        &mut self.refresh_wanted
    }
    pub fn last_scan_mut(&mut self) -> &mut Instant {
        &mut self.last_scan
    }
    /// A station was just asked for.
    pub fn set_starting(&mut self, name: &str) {
        self.playback = Playback::Starting {
            name: name.to_string(),
            loading: None,
        };
    }
    /// A paused station is being resumed.
    pub fn set_resuming(&mut self) {
        self.playback = Playback::Resuming;
    }
    /// This station loads behind the one that plays.
    pub fn set_incoming(&mut self, incoming: Incoming) {
        self.playback = Playback::Switching(Switch {
            incoming,
            asked: Instant::now(),
            handover: None,
        });
    }
    /// The stream has gone over, and the new station is heard in `wait`.
    pub fn set_handover_in(&mut self, wait: Duration) {
        if let Playback::Switching(switch) = &mut self.playback {
            switch.handover = Some(Handover {
                at: Instant::now() + wait,
                station: String::new(),
                station_url: String::new(),
            });
        }
    }
    /// Nothing is being started.
    pub fn clear_playback(&mut self) {
        self.playback = Playback::Idle;
    }
}
