//! The answers of the commands, and what the screen does with each.

use std::sync::Arc;

use streamer_core::check::Checked;
use streamer_core::config::SavedState;
use streamer_core::renderer::Renderer;
use streamer_core::session::PcmSession;
use streamer_core::stream::TrackInfo;
use streamer_core::stream::live::Live;
use streamer_core::upnp::TransportState;

use super::{App, Command, Handover, Playback, Search};

/// An answer to a [`Command`].
// The messages are sent one at a time over a channel: a smaller variant costs no more than a
// state of the renderer, which is the largest.
#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub enum Msg {
    /// The renderers found.
    Scanned(Result<Vec<Renderer>, String>),
    /// The renderer that was used last, found at its saved address; or why it was not.
    Connected(Result<Box<Renderer>, String>),
    /// The state of the renderer with this uuid.
    Status {
        uuid: String,
        result: Result<Playing, String>,
    },
    /// A station is being fetched and its buffer is filling. Sent while it is still loading,
    /// so that the buffer can be shown from the first moment.
    Loading(Arc<Live>),
    /// A station started playing on a renderer, in a new session. The session must be kept
    /// while it plays: it holds the stream the renderer gets its audio from.
    Playing {
        /// The name of the station.
        station: String,
        session: Arc<PcmSession>,
        /// The address of the station, in the playlist.
        station_url: String,
    },
    /// A station was given to the renderer as it is: it fetches the stream itself, and there is
    /// no session, no buffer of ours and no lag to wait for.
    PlayingDirect {
        /// The name of the station.
        station: String,
        /// The address of the station, in the playlist.
        station_url: String,
    },
    /// The stream went over to another station. The renderer still plays what it holds of the
    /// old one until `heard_at`.
    Switched {
        /// The name of the station.
        station: String,
        /// The address of the station, in the playlist.
        station_url: String,
        /// When the new station is heard.
        heard_at: std::time::Instant,
        /// How long the renderer plays behind the stream, as it was used for `heard_at`.
        lag: std::time::Duration,
        /// How many readings of the renderer's position that stands on; none is a guess.
        lag_samples: usize,
    },
    /// Playback was stopped.
    Stopped,
    /// A check is under way: this many of the streams are done.
    CheckProgress { done: usize, total: usize },
    /// A check is done. `updates` are the playlist attributes found for each stream URL.
    Checked {
        updates: Vec<(String, Vec<(String, String)>)>,
        ok: usize,
        failed: usize,
        /// What was found, when a single station was checked: its quality, what it is, and
        /// whether it names its songs, with the song that it said as an example.
        detail: Option<Checked>,
        /// Whether the playlist was changed, or why it could not be written.
        saved: Result<bool, String>,
    },
    /// A check could not even start.
    CheckFailed(String),
    /// A command worked.
    Done(Done),
    /// A start of this station did not work, and is tried again while the command still runs
    /// (the renderer may have been asleep).
    Retrying { station: String },
    /// A start behind a station that plays failed: that one plays on.
    SwitchFailed {
        /// The name of the station that was asked for.
        station: String,
        failure: SwitchFailure,
    },
    /// A command failed.
    Failed(Failure),
}

/// What a command that worked has done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Done {
    Paused,
    /// A paused station plays again.
    Resumed,
    /// The volume is now this.
    Volume(u8),
    /// The renderer is muted (`true`) or not.
    Muted(bool),
}

/// What the renderer was asked to do when it failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Start a station, or resume one.
    Play,
    Pause,
    Stop,
    Volume,
    Mute,
}

/// Why a command failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The renderer has no volume control.
    NoVolumeControl,
    /// The renderer, the network or the station said no.
    Failed { action: Action, error: String },
    /// A command that has nothing to do with the renderer got to it.
    Unexpected,
}

/// Why a station could not be switched to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchFailure {
    /// The stream of the station did not fill: nothing was touched, and what played goes on.
    Station(String),
    /// The renderer or the network said no.
    Renderer(String),
}

/// What the active renderer is doing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Playing {
    /// What the renderer's transport is doing.
    pub state: TransportState,
    /// The name of the station, or the title the renderer reports.
    pub title: Option<String>,
    /// The stream URL, as the renderer reports it.
    pub uri: Option<String>,
    /// The song, as the renderer reports it: for a stream that goes straight to the renderer,
    /// which reads what the station says itself. A relayed stream's song is `App::track`.
    pub track: Option<TrackInfo>,
    /// The address (in the playlist) of the station that is loaded, when it is one of them.
    pub station_url: Option<String>,
    /// The audio quality from the playlist, such as `24-bit/192 kHz | ~5580 kbps`.
    pub quality: Option<String>,
    /// What the stream is, from the playlist: `Ogg FLAC`, `FLAC`, ...
    pub container: Option<String>,
    /// Time into the track.
    pub position: Option<String>,
    /// Length of the track; none for a live stream.
    pub duration: Option<String>,
    /// Volume 0 to 100, if the renderer has volume control.
    pub volume: Option<u8>,
    /// Whether it is muted.
    pub muted: Option<bool>,
}

/// What a check of one station found, as a line: `Jazz FM: 24-bit/96 kHz, Ogg FLAC, song
/// information: yes (Thompson Twins – Hold Me Now)`.
pub fn describe_check(checked: &Checked) -> String {
    let name = &checked.station.name;
    match &checked.result {
        Err(error) => format!("{name}: {}", streamer_core::check::describe(error)),
        Ok(info) => {
            let mut parts = Vec::new();
            let quality = streamer_core::check::quality(info);
            if !quality.is_empty() {
                parts.push(quality);
            }
            parts.push(info.container.label().to_string());
            match info.names_songs() {
                Some(true) => {
                    let song = info
                        .track
                        .as_ref()
                        .and_then(TrackInfo::headline)
                        .unwrap_or_default();
                    parts.push(format!("song information: yes ({song})"));
                }
                Some(false) => parts.push("song information: none".to_string()),
                // a kind of stream that is not looked at
                None => parts.push("song information: not checked for this kind".to_string()),
            }
            format!("{name}: {}", parts.join(", "))
        }
    }
}

impl Done {
    /// What the status line says about it.
    fn text(self) -> String {
        match self {
            Done::Paused => "Paused".to_string(),
            Done::Resumed => "Playing".to_string(),
            Done::Volume(level) => format!("Volume {level}"),
            Done::Muted(true) => "Muted".to_string(),
            Done::Muted(false) => "Unmuted".to_string(),
        }
    }
}

impl Failure {
    /// What the status line says about it.
    fn text(self) -> String {
        match self {
            Failure::NoVolumeControl => "This renderer has no volume control".to_string(),
            Failure::Failed { action, error } => {
                let what = match action {
                    Action::Play => "start playback",
                    Action::Pause => "pause",
                    Action::Stop => "stop",
                    Action::Volume => "change the volume",
                    Action::Mute => "change mute",
                };
                format!("Cannot {what}: {error}")
            }
            Failure::Unexpected => "Unexpected command".to_string(),
        }
    }
}

impl SwitchFailure {
    /// What the status line says about it, for the station that was asked for.
    fn text(self, station: &str) -> String {
        match self {
            SwitchFailure::Station(error) => {
                format!("Cannot start {station}: {error}. The station that was playing goes on")
            }
            SwitchFailure::Renderer(error) => format!("Cannot start playback: {error}"),
        }
    }
}

impl App {
    /// Handles an answer and returns what to do next.
    pub fn on_msg(&mut self, msg: Msg) -> Vec<Command> {
        if matches!(msg, Msg::Status { .. }) {
            self.refresh_in_flight = false;
        }
        match msg {
            Msg::Scanned(result) => self.on_scanned(result),
            Msg::Connected(result) => self.on_connected(result),
            Msg::Status { uuid, result } => self.on_status(&uuid, result),
            Msg::Loading(live) => {
                self.on_loading(live);
                Vec::new()
            }
            Msg::CheckProgress { done, total } => {
                self.checking = Some((done, total));
                Vec::new()
            }
            Msg::Checked {
                updates,
                ok,
                failed,
                detail,
                saved,
            } => self.on_checked(&updates, ok, failed, detail, saved),
            Msg::CheckFailed(error) => {
                self.checking = None;
                self.error(format!("Cannot check: {error}"));
                Vec::new()
            }
            Msg::Playing {
                station,
                session,
                station_url,
            } => self.apply_started(&station, session, station_url),
            Msg::PlayingDirect {
                station,
                station_url,
            } => {
                // whatever stream of ours there was is not needed any more
                self.session = None;
                self.apply_switched(&station, station_url, "direct")
            }
            Msg::Switched {
                station,
                station_url,
                heard_at,
                lag,
                lag_samples,
            } => {
                tracing::debug!(
                    ?lag,
                    lag_samples,
                    "tui: the stream went over to the new station"
                );
                self.on_switched(station, station_url, heard_at)
            }
            Msg::Stopped => self.on_stopped(),
            Msg::Retrying { station } => {
                self.info(format!(
                    "{station} did not start: trying again (the renderer may have been asleep)"
                ));
                Vec::new()
            }
            Msg::SwitchFailed { station, failure } => {
                // the new station did not come: what played goes on, and its buffer stays
                if matches!(self.playback, Playback::Switching(_)) {
                    self.playback = Playback::Idle;
                }
                self.error(failure.text(&station));
                Vec::new()
            }
            Msg::Done(done) => {
                if matches!(self.playback, Playback::Resuming) {
                    self.playback = Playback::Idle;
                }
                self.info(done.text());
                vec![Command::Refresh]
            }
            Msg::Failed(failure) => {
                // a station that was starting and failed has no buffer any more
                if matches!(
                    self.playback,
                    Playback::Starting { .. } | Playback::Resuming
                ) {
                    self.playback = Playback::Idle;
                }
                self.error(failure.text());
                Vec::new()
            }
        }
    }

    /// The renderers that a search found, or why it found none.
    fn on_scanned(&mut self, result: Result<Vec<Renderer>, String>) -> Vec<Command> {
        let merging = self.search == Search::Merging;
        match result {
            Ok(found) if merging => {
                // the renderer in use was reached directly: the others are added to the list
                self.search = Search::Idle;
                let active = self.active_renderer().map(|r| r.uuid.clone());
                for renderer in found {
                    match self.renderers.iter().position(|r| r.uuid == renderer.uuid) {
                        None => self.renderers.push(renderer),
                        // a renderer that has another address now is known by the new one; the
                        // one in use is left as it is
                        Some(i) if active.as_deref() != Some(renderer.uuid.as_str()) => {
                            self.renderers[i] = renderer;
                        }
                        Some(_) => {}
                    }
                }
            }
            Err(error) if merging => {
                // nothing is wrong with the renderer in use: the list is what it was
                self.search = Search::Idle;
                tracing::debug!(%error, "tui: the search for other renderers failed");
            }
            Ok(renderers) => {
                self.search = Search::Idle;
                let keep = self.active_renderer().map(|r| r.uuid.clone());
                self.renderers = renderers;
                self.active =
                    keep.and_then(|uuid| self.renderers.iter().position(|r| r.uuid == uuid));
                if self.active.is_none() {
                    self.playing = None;
                    self.active = self.choose_renderer();
                }
                if self.renderers.is_empty() {
                    self.error("No renderers found: press r to search again");
                    return Vec::new();
                }
                match self.active {
                    Some(_) => return vec![Command::Refresh],
                    None => self.open_picker(),
                }
            }
            Err(error) => {
                self.search = Search::Idle;
                self.error(format!("Search failed: {error}"));
            }
        }
        Vec::new()
    }

    /// The saved renderer, found at its saved address, or why it was not.
    fn on_connected(&mut self, result: Result<Box<Renderer>, String>) -> Vec<Command> {
        match result {
            Ok(renderer) => {
                self.renderers = vec![*renderer];
                self.active = Some(0);
                // the others are looked for meanwhile, so that the list is whole when it is opened
                self.search = Search::Merging;
                self.last_scan = std::time::Instant::now();
                vec![Command::Refresh, Command::Scan]
            }
            Err(error) => {
                // not there (it is off, or has another address): search for it like for any
                let name = match std::mem::replace(&mut self.search, Search::Scanning) {
                    Search::Connecting(name) => name,
                    _ => String::new(),
                };
                tracing::debug!(%error, "the saved renderer was not found at its address");
                self.info(format!("{name} was not at its saved address: searching..."));
                vec![Command::Scan]
            }
        }
    }

    /// What the renderer with this uuid is doing.
    fn on_status(&mut self, uuid: &str, result: Result<Playing, String>) -> Vec<Command> {
        // an answer from a renderer that is no longer active is dropped
        if !self.active_renderer().is_some_and(|r| r.uuid == uuid) {
            return Vec::new();
        }
        match result {
            Ok(playing) if self.is_switching() && self.playing.is_some() => {
                self.on_status_while_switching(&playing);
                Vec::new()
            }
            Ok(playing) => self.on_status_read(playing),
            Err(error) => {
                self.error(format!("Cannot read the state: {error}"));
                Vec::new()
            }
        }
    }

    /// A station is loading behind the one that plays: the top block stays as it is, except for
    /// the volume, which can be changed.
    fn on_status_while_switching(&mut self, playing: &Playing) {
        if let Some(shown) = self.playing.as_mut() {
            shown.volume = playing.volume;
            shown.muted = playing.muted;
        }
        // a renderer that has stopped is not hidden by the frozen block
        if playing.state.is_idle() {
            let text = format!(
                "The renderer reports {} while a station is loading",
                playing.state
            );
            if self.notice.as_ref().is_none_or(|n| n.text != text) {
                self.error(text);
            }
        }
    }

    /// The state of the renderer, as it is shown.
    fn on_status_read(&mut self, mut playing: Playing) -> Vec<Command> {
        // Every station goes through the same stream, so the renderer reports the same address
        // whatever is heard. The station that is heard is the one this program put in the stream.
        if self.session.is_some()
            && let Some(station) = self
                .last_started
                .as_deref()
                .and_then(|url| self.list.stations.iter().find(|s| s.url == url))
        {
            playing.title = Some(station.name.clone());
            playing.quality = station.description.clone();
            playing.container = station.container.clone();
            playing.station_url = Some(station.url.clone());
        }
        // the first time the renderer is heard from: start the station that was started last
        let first = self.autostart.take();
        let commands = first
            .map(|(url, state)| self.autostart(&url, state, &playing))
            .unwrap_or_default();
        self.note_station_state(&playing);
        self.playing = Some(playing);
        // a station that was left paused is shown as paused
        if let (Playback::Held(url), Some(playing)) = (&self.playback, &mut self.playing) {
            playing.state = TransportState::Paused;
            playing.station_url = Some(url.clone());
        }
        commands
    }

    /// The buffer of a station that starts loading.
    fn on_loading(&mut self, live: Arc<Live>) {
        match &mut self.playback {
            // the buffer of the station that is loading behind the one that plays
            Playback::Switching(switch) => switch.incoming.live = Some(live),
            Playback::Starting { loading, .. } => *loading = Some(live),
            // a station that was given up meanwhile: its buffer is of no interest
            _ => {}
        }
    }

    /// A check is done: what it found goes into the stations and onto the status line.
    fn on_checked(
        &mut self,
        updates: &[(String, Vec<(String, String)>)],
        ok: usize,
        failed: usize,
        detail: Option<Checked>,
        saved: Result<bool, String>,
    ) -> Vec<Command> {
        self.checking = None;
        for (url, attributes) in updates {
            if let Some(station) = self.list.stations.iter_mut().find(|s| &s.url == url) {
                streamer_core::check::apply(station, attributes);
            }
        }
        let counts = match (detail, failed) {
            // one station: what was found, so that the answer is on the screen
            (Some(detail), _) => describe_check(&detail),
            (None, 0) => format!("Checked {ok}"),
            (None, _) => format!("Checked {}: {ok} ok, {failed} not readable", ok + failed),
        };
        match saved {
            Ok(true) => self.info(format!("{counts}. Playlist updated")),
            Ok(false) => self.info(format!("{counts}. Playlist was already up to date")),
            Err(error) => self.error(format!("{counts}, but the playlist was not saved: {error}")),
        }
        vec![Command::Refresh]
    }

    /// The stream went over to the station that loaded behind the one that played.
    fn on_switched(
        &mut self,
        station: String,
        station_url: String,
        heard_at: std::time::Instant,
    ) -> Vec<Command> {
        // the renderer plays what it holds of the old station first: until then the top block
        // shows the station that is heard
        if heard_at > std::time::Instant::now()
            && let Playback::Switching(switch) = &mut self.playback
        {
            let text = format!("Playing {station}");
            switch.handover = Some(Handover {
                at: heard_at,
                station,
                station_url,
            });
            self.info(text);
            return Vec::new();
        }
        self.apply_switched(&station, station_url, "immediate")
    }

    /// Playback was stopped.
    fn on_stopped(&mut self) -> Vec<Command> {
        if let Playback::Held(url) = std::mem::take(&mut self.playback) {
            self.last_started = Some(url);
        }
        self.station_state = SavedState::Stopped;
        self.session = None;
        self.info("Stopped");
        vec![Command::Refresh]
    }
}
