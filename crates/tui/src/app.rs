//! The state of the terminal UI and what the keys do. No terminal and no network in here, so
//! all of it can be tested.

use crate::glyphs::Glyphs;
use std::sync::Arc;
use streamer_core::check::Checked;
use streamer_core::config::{SavedRenderer, SavedState, SavedStation};
use streamer_core::playlist::{self, Station};
use streamer_core::renderer::Renderer;
use streamer_core::session::PcmSession;
use streamer_core::stream::TrackInfo;
use streamer_core::stream::live::{Live, LiveStatus};
use streamer_core::upnp::TransportState;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::widgets::ListState;

#[cfg(test)]
impl App {
    /// For the tests of the screen: a station was just asked for.
    pub fn set_starting(&mut self, name: &str) {
        self.playback = Playback::Starting {
            name: name.to_string(),
            loading: None,
        };
    }

    /// For the tests of the screen: a paused station is being resumed.
    pub fn set_resuming(&mut self) {
        self.playback = Playback::Resuming;
    }

    /// For the tests of the screen: this station loads behind the one that plays.
    pub fn set_incoming(&mut self, incoming: Incoming) {
        self.playback = Playback::Switching(Switch {
            incoming,
            asked: std::time::Instant::now(),
            handover: None,
        });
    }

    /// For the tests of the screen: the stream has gone over, and the new station is heard in
    /// `wait`.
    pub fn set_handover_in(&mut self, wait: std::time::Duration) {
        if let Playback::Switching(switch) = &mut self.playback {
            switch.handover = Some(Handover {
                at: std::time::Instant::now() + wait,
                station: String::new(),
                station_url: String::new(),
            });
        }
    }

    /// For the tests of the screen: nothing is being started.
    pub fn clear_playback(&mut self) {
        self.playback = Playback::Idle;
    }
}

/// What the renderer already does with the station that is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Already {
    Starting,
    Resuming,
    Playing,
}

impl Already {
    /// As it is told on the status line: `Jazz is already playing`.
    fn word(self) -> &'static str {
        match self {
            Already::Starting => "starting",
            Already::Resuming => "resuming",
            Already::Playing => "playing",
        }
    }
}

/// How much one press of `+` or `-` changes the volume.
pub const VOLUME_STEP: i16 = 1;

/// Something to do on the network. The event loop runs it and answers with a [`Msg`].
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
                | Command::Switch(_)
                | Command::CancelSwitch
                | Command::Stop
        )
    }

    /// Whether this is a start that the program makes by itself, and can be taken back by
    /// [`Command::replaces_automatic_start`].
    pub fn is_automatic(&self) -> bool {
        matches!(self, Command::AutoPlay(_) | Command::Switch(_))
    }
}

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

/// A message under the lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub error: bool,
    /// When it was put up: it fades away from there.
    pub shown: std::time::Instant,
}

/// How long a notice of `characters` stays at full strength: time to read it, longer for an error.
fn hold_time(characters: usize, error: bool) -> std::time::Duration {
    let reading = std::time::Duration::from_millis(3000 + 45 * characters as u64);
    if error {
        reading + std::time::Duration::from_secs(4)
    } else {
        reading
    }
}

/// How long the fade itself takes.
const FADE: std::time::Duration = std::time::Duration::from_millis(1500);

impl Notice {
    pub fn new(text: impl Into<String>, error: bool) -> Notice {
        Notice {
            text: text.into(),
            error,
            shown: std::time::Instant::now(),
        }
    }

    /// How strong the notice is after `age`: 1.0 while it is read, then down to 0.0, when it is
    /// gone.
    pub fn strength_at(&self, age: std::time::Duration) -> f32 {
        let hold = hold_time(self.text.chars().count(), self.error);
        match age.checked_sub(hold) {
            None => 1.0,
            Some(fading) if fading >= FADE => 0.0,
            Some(fading) => 1.0 - fading.as_secs_f32() / FADE.as_secs_f32(),
        }
    }

    /// How strong the notice is now.
    pub fn strength(&self) -> f32 {
        self.strength_at(self.shown.elapsed())
    }
}

/// A station that is being loaded while another one still plays.
pub struct Incoming {
    /// Its name.
    pub name: String,
    /// Its buffer, once it exists.
    pub live: Option<Arc<Live>>,
    /// How full its buffer is: read again for every draw.
    pub buffer: Option<LiveStatus>,
}

/// The stream went over to a station that loaded behind the one that played. The renderer still
/// plays what it holds of the old one until `at`.
pub struct Handover {
    /// When the new station is heard.
    pub at: std::time::Instant,
    /// The name of the station.
    pub station: String,
    /// The address of the station, in the playlist.
    pub station_url: String,
}

/// A station that loads behind the one that plays: the one that plays is shown as it was until
/// the new one is heard.
pub struct Switch {
    pub incoming: Incoming,
    /// When Enter was pressed on the station.
    pub asked: std::time::Instant,
    /// Set once the stream has gone over: the top block is the one of the station that is still
    /// heard until then.
    pub handover: Option<Handover>,
}

/// What this program is doing to start a station on the renderer. Only one of these is true at a
/// time, so the screen can never be in two of them at once.
#[derive(Default)]
pub enum Playback {
    /// Nothing is being started; what plays is what the renderer says.
    #[default]
    Idle,
    /// The station that was paused when the program was left last (its address): it is shown as
    /// paused, and the resume key starts it, but nothing has been sent to the renderer.
    Held(String),
    /// A station was just asked for and is not playing yet.
    Starting {
        /// Its name.
        name: String,
        /// Its buffer, while it loads: it has no session yet.
        loading: Option<Arc<Live>>,
    },
    /// A paused station is being resumed and is not playing again yet.
    Resuming,
    /// A station is loading behind the one that plays, or the stream went over to it.
    Switching(Switch),
}

/// What the keys go to, when it is not the list of stations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Overlay {
    #[default]
    None,
    /// The filter is being typed: letters go to it.
    Filter,
    /// The renderer list is open, with this row selected.
    Picker(usize),
    /// The box that lists all the keys.
    Help,
}

/// Where the program is in finding renderers.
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

/// The list of stations, what narrows it and which row is selected.
pub struct StationList {
    pub stations: Vec<Station>,
    /// Text typed after `/`; only stations whose name contains it are listed.
    pub filter: String,
    /// The selected row of the visible stations.
    pub selected: usize,
    /// The scroll position of the list. It must live as long as the app: a list that starts from
    /// a fresh state on every draw jumps instead of scrolling.
    pub scroll: ListState,
}

impl StationList {
    pub fn new(stations: Vec<Station>) -> StationList {
        StationList {
            stations,
            filter: String::new(),
            selected: 0,
            scroll: ListState::default(),
        }
    }

    /// Indices into `stations` of the stations that match the filter.
    pub fn visible(&self) -> Vec<usize> {
        let filter = self.filter.to_lowercase();
        self.stations
            .iter()
            .enumerate()
            .filter(|(_, s)| filter.is_empty() || s.name.to_lowercase().contains(&filter))
            .map(|(i, _)| i)
            .collect()
    }

    /// The station on the selected row.
    pub fn selected_station(&self) -> Option<&Station> {
        let visible = self.visible();
        visible.get(self.selected).map(|&i| &self.stations[i])
    }

    /// Back to the top of the list, for when the stations shown have changed.
    pub fn reset(&mut self) {
        self.selected = 0;
        self.scroll = ListState::default();
    }

    /// Moves the selection, and holds it at the ends.
    pub fn move_selection(&mut self, by: isize) {
        let last = self.visible().len().saturating_sub(1);
        self.selected = self.selected.saturating_add_signed(by).min(last);
    }

    /// Selects the last row.
    pub fn select_last(&mut self) {
        self.selected = self.visible().len().saturating_sub(1);
    }

    /// Selects this station and shows all of them, so that the filter does not hide it.
    pub fn select_index(&mut self, index: usize) {
        self.filter.clear();
        self.selected = index;
    }
}

/// Everything the screen shows.
pub struct App {
    pub list: StationList,
    pub renderers: Vec<Renderer>,
    /// Index into `renderers` of the renderer being controlled.
    pub active: Option<usize>,
    /// What has the keys besides the list: the filter, the renderer list, the help box.
    pub overlay: Overlay,
    pub search: Search,
    /// What is being started on the renderer.
    pub playback: Playback,
    /// How full the buffer of the station is. Read again before every draw.
    pub buffer: Option<LiveStatus>,
    /// The song that is heard, from the session. Read again before every draw, because a song
    /// changes at a moment of its own.
    pub track: Option<TrackInfo>,
    /// Which frame of the spinner is shown; it advances while something is loading.
    pub spinner_frame: usize,
    /// A check of streams is running: (done, total).
    pub checking: Option<(usize, usize)>,
    pub playing: Option<Playing>,
    pub notice: Option<Notice>,
    pub should_quit: bool,
    /// The stream the renderer is played to, kept for as long as it plays. Every station goes
    /// through it, so the renderer's own report never says which one is heard.
    pub session: Option<Arc<PcmSession>>,
    /// Set when the screen should read the renderer's state again at once.
    refresh_wanted: bool,
    /// A read of the renderer's state is under way: another is not started meanwhile.
    refresh_in_flight: bool,
    /// The configuration file, which keeps the renderer and the station that were used last.
    config_path: Option<std::path::PathBuf>,
    /// The symbols to draw.
    pub glyphs: Glyphs,
    /// A renderer the user asked for on the command line (name or uuid).
    device_hint: Option<String>,
    /// The renderer that the configuration file holds (the one that was used last).
    saved: Option<SavedRenderer>,
    /// When a search last started, for the one that runs now and then in the background.
    last_scan: std::time::Instant,
    /// The station that the configuration file holds (the one started last).
    saved_station: Option<SavedStation>,
    /// The address of the station to start when the renderer's state is first known, if it is
    /// not playing anything then: the one that was started last.
    autostart: Option<(String, SavedState)>,
    /// The address of the station that was started last from here.
    last_started: Option<String>,
    /// What that station was doing last, as far as this program knows.
    station_state: SavedState,
}

impl App {
    /// A new app. `device_hint` picks the renderer without asking once it is found.
    pub fn new(stations: Vec<Station>, device_hint: Option<String>) -> App {
        App {
            list: StationList::new(stations),
            renderers: Vec::new(),
            active: None,
            overlay: Overlay::None,
            search: Search::Scanning,
            playback: Playback::Idle,
            buffer: None,
            track: None,
            spinner_frame: 0,
            checking: None,
            playing: None,
            notice: None,
            should_quit: false,
            session: None,
            refresh_wanted: false,
            refresh_in_flight: false,
            config_path: None,
            glyphs: Glyphs::UNICODE,
            device_hint,
            saved: None,
            last_scan: std::time::Instant::now(),
            saved_station: None,
            autostart: None,
            last_started: None,
            station_state: SavedState::Playing,
        }
    }

    /// Tells the app where the configuration file is: what is learned about the renderer and the
    /// station in use is written there by [`App::save_config`].
    pub fn with_config_path(mut self, path: Option<std::path::PathBuf>) -> App {
        self.config_path = path;
        self
    }

    /// Writes the renderer and the station in use into the configuration file, when they are not
    /// what it says already, so that the next start finds them without a search. A failure is
    /// shown on the status line.
    pub fn save_config(&mut self) {
        let Some(path) = self.config_path.clone() else {
            return;
        };
        if let Some(saved) = self.renderer_to_save()
            && let Err(error) = streamer_core::config::save_renderer(&path, &saved)
        {
            tracing::debug!(%error, "the configuration could not be written");
            self.error(format!("Could not save the renderer: {error}"));
        }
        if let Some(saved) = self.station_to_save()
            && let Err(error) = streamer_core::config::save_station(&path, &saved)
        {
            tracing::debug!(%error, "the configuration could not be written");
            self.error(format!("Could not save the station: {error}"));
        }
    }

    /// Decides which of the commands that are due are run: a station that went over by itself
    /// is read from the renderer at once, and a read that is under way is not asked for again.
    pub fn admit(&mut self, mut commands: Vec<Command>) -> Vec<Command> {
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

    /// Reads the state of the buffers and the song again, for every draw: the buffer fills and
    /// drains all the time.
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
        // old one stays with the rest of the block. The song is read from the relay's timeline,
        // which runs ahead of the clock when the renderer takes a new connection's first seconds
        // at once, so it would clear the song before the station changes.
        if !matches!(self.playback, Playback::Switching(_)) {
            self.track = self.session.as_ref().and_then(|session| session.track());
        }
    }

    /// Tells the app about the station that was started last (from the configuration file).
    /// With `start` it is started again, once the renderer's state is first known and shows that
    /// it is not playing something else.
    pub fn with_saved_station(mut self, saved: Option<SavedStation>, start: bool) -> App {
        if start {
            self.autostart = saved.as_ref().map(|s| (s.url.clone(), s.state));
        }
        self.saved_station = saved;
        self
    }

    /// The station to write into the configuration file: the one that was started last, and what
    /// it is doing, when the file does not say so. Asking again gives `None` until another station is started.
    pub fn station_to_save(&mut self) -> Option<SavedStation> {
        let url = self.last_started.as_ref()?;
        let name = self
            .list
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

    /// Tells the app about the renderer that was used last (from the configuration file). Unless
    /// a renderer was asked for on the command line, it is looked for at its saved address
    /// first, which takes a moment where a search takes seconds.
    pub fn with_saved_renderer(mut self, saved: Option<SavedRenderer>) -> App {
        if self.device_hint.is_none()
            && let Some(saved) = &saved
        {
            self.search = Search::Connecting(saved.name.clone());
        }
        self.saved = saved;
        self
    }

    /// What to do first: find the saved renderer, or else search.
    pub fn first_command(&self) -> Command {
        match (&self.search, &self.saved) {
            (Search::Connecting(_), Some(saved)) => Command::Connect(saved.clone()),
            _ => Command::Scan,
        }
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

    /// What the renderer already does with this station, if it plays it, starts it or resumes
    /// it. A station that is paused or stopped is none of these: asking for it starts it again.
    fn already(&self, station: &Station) -> Option<Already> {
        let starting = match &self.playback {
            Playback::Starting { name, .. } => *name == station.name,
            Playback::Switching(switch) => switch.incoming.name == station.name,
            _ => false,
        };
        if starting {
            return Some(Already::Starting);
        }
        let loaded = self.playing.as_ref().and_then(|p| p.station_url.as_deref())
            == Some(station.url.as_str());
        match (
            loaded,
            matches!(self.playback, Playback::Resuming),
            self.is_playing(),
        ) {
            (true, true, _) => Some(Already::Resuming),
            (true, false, true) => Some(Already::Playing),
            _ => None,
        }
    }

    /// A station started on the renderer, in a new session.
    fn apply_started(
        &mut self,
        station: &str,
        session: Arc<PcmSession>,
        station_url: String,
    ) -> Vec<Command> {
        self.playback = Playback::Idle;
        self.last_started = Some(station_url);
        self.session = Some(session);
        self.info(format!("Playing {station}"));
        vec![Command::Refresh]
    }

    /// The station that loaded behind the one that played is the one that is heard now: the top
    /// block shows it, with its buffer. `trigger` says why now, for the log.
    fn apply_switched(
        &mut self,
        station: &str,
        station_url: String,
        trigger: &str,
    ) -> Vec<Command> {
        let asked = match &self.playback {
            Playback::Switching(switch) => Some(switch.asked),
            _ => None,
        };
        self.playback = Playback::Idle;
        self.last_started = Some(station_url);
        tracing::debug!(
            trigger,
            since_enter = ?asked.map(|t| t.elapsed()),
            "tui: the new station is shown"
        );
        self.info(format!("Playing {station}"));
        vec![Command::Refresh]
    }

    /// Shows the station that is heard now, when it was waiting for the old one to be played
    /// out. Returns whether it did.
    fn flush_handover(&mut self, trigger: &str) -> bool {
        let Playback::Switching(switch) = &mut self.playback else {
            return false;
        };
        let Some(handover) = switch.handover.take() else {
            return false;
        };
        self.apply_switched(&handover.station, handover.station_url, trigger);
        self.refresh_wanted = true;
        true
    }

    /// How long until the station that is loading behind the one that plays is heard, once the
    /// stream has gone over to it.
    pub fn plays_in(&self) -> Option<std::time::Duration> {
        let Playback::Switching(Switch {
            handover: Some(handover),
            ..
        }) = &self.playback
        else {
            return None;
        };
        Some(
            handover
                .at
                .saturating_duration_since(std::time::Instant::now()),
        )
    }

    /// Notes that the station that was started here plays or is paused, as the renderer says,
    /// so that the file says what it was doing when the program is left.
    fn note_station_state(&mut self, playing: &Playing) {
        if matches!(
            self.playback,
            Playback::Starting { .. } | Playback::Resuming
        ) || self.last_started.is_none()
        {
            return;
        }
        if playing.station_url.as_deref() != self.last_started.as_deref() {
            return;
        }
        match playing.state {
            TransportState::Playing => self.station_state = SavedState::Playing,
            TransportState::Paused => self.station_state = SavedState::Paused,
            _ => {}
        }
    }

    /// The song to show.
    ///
    /// A stream that goes through the relay has its song from the relay, which read it from the
    /// stream, and only from there: what the renderer reports back is what it was told, which
    /// is the name of the station when the station says no song, and that is no song. For a stream
    /// that goes straight to the renderer, it is what the renderer reports, which it read from
    /// the stream itself.
    pub fn current_track(&self) -> Option<&TrackInfo> {
        // a song with nothing in it is no song
        if let Some(song) = self.track.as_ref().filter(|t| !t.is_empty()) {
            return Some(song);
        }
        if self.session.is_some() {
            // through the stream of this program: what the renderer reports is only what it
            // was told
            return None;
        }
        self.playing
            .as_ref()
            .and_then(|p| p.track.as_ref())
            .filter(|t| !t.is_empty())
    }

    /// Whether a station is loading behind the one that plays, and the stream has not gone over
    /// to it yet.
    pub fn is_tuning(&self) -> bool {
        matches!(&self.playback, Playback::Switching(switch) if switch.handover.is_none())
    }

    /// Gives up the station that loads behind the one that plays; it goes on.
    fn cancel_switch(&mut self) -> Vec<Command> {
        self.playback = Playback::Idle;
        self.info("Cancelled: the station that plays goes on");
        vec![Command::CancelSwitch]
    }

    /// The name of the station that was just asked for and is not playing yet.
    pub fn starting_name(&self) -> Option<&str> {
        match &self.playback {
            Playback::Starting { name, .. } => Some(name),
            _ => None,
        }
    }

    /// Whether a paused station is being resumed and is not playing again yet.
    pub fn is_resuming(&self) -> bool {
        matches!(self.playback, Playback::Resuming)
    }

    /// The station that is loading behind the one that plays, if there is one.
    pub fn incoming(&self) -> Option<&Incoming> {
        match &self.playback {
            Playback::Switching(switch) => Some(&switch.incoming),
            _ => None,
        }
    }

    /// Whether the renderer is playing.
    pub fn is_playing(&self) -> bool {
        self.playing.as_ref().is_some_and(|p| p.state.is_playing())
    }

    /// What the `p` key does now, for the line of key hints: `pause` while playing, `resume`
    /// otherwise.
    pub fn pause_key_action(&self) -> &'static str {
        if self.is_playing() { "pause" } else { "resume" }
    }

    /// Whether something is loading: a station asked for, a paused one resumed, or a loading
    /// state reported by the renderer. The top block shows a spinner meanwhile.
    pub fn is_loading(&self) -> bool {
        matches!(
            self.playback,
            Playback::Starting { .. } | Playback::Resuming
        ) || self
            .playing
            .as_ref()
            .is_some_and(|p| p.state.is_transitioning())
    }

    /// Moves the spinner on by one frame, while something is loading.
    pub fn tick_spinner(&mut self) {
        if self.plays_in().is_some_and(|left| left.is_zero()) {
            self.flush_handover("timer");
        }
        // a notice that has faded away is taken off
        if self.notice.as_ref().is_some_and(|n| n.strength() <= 0.0) {
            self.notice = None;
        }
        if self.is_loading() {
            self.spinner_frame = self.spinner_frame.wrapping_add(1);
        }
    }

    /// The renderer being controlled.
    pub fn active_renderer(&self) -> Option<&Renderer> {
        self.active.and_then(|i| self.renderers.get(i))
    }

    fn info(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice::new(text, false));
    }

    pub fn error(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice::new(text, true));
    }

    /// Handles a key and returns what to do on the network.
    pub fn on_key(&mut self, key: KeyEvent) -> Vec<Command> {
        // the help box takes every key: it closes, or quits, and nothing else happens behind it
        if self.overlay == Overlay::Help {
            let ctrl_c =
                key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c');
            match key.code {
                _ if ctrl_c => self.should_quit = true,
                KeyCode::Char('q') => self.should_quit = true,
                KeyCode::Char('h' | '?') | KeyCode::Esc => self.overlay = Overlay::None,
                _ => {}
            }
            return Vec::new();
        }
        self.notice = None;
        // what pause and stop act on is the stream, whichever station is in it: nothing waits
        // for the keys
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.should_quit = true;
            return Vec::new();
        }
        match self.overlay {
            Overlay::Picker(row) => return self.on_picker_key(key, row),
            Overlay::Filter => {
                self.on_filter_key(key);
                return Vec::new();
            }
            Overlay::None | Overlay::Help => {}
        }
        match key.code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Up | KeyCode::Char('k') => self.list.move_selection(-1),
            KeyCode::Down | KeyCode::Char('j') => self.list.move_selection(1),
            KeyCode::PageUp => self.list.move_selection(-10),
            KeyCode::PageDown => self.list.move_selection(10),
            KeyCode::Home | KeyCode::Char('g') => self.list.reset(),
            KeyCode::End | KeyCode::Char('G') => self.list.select_last(),
            KeyCode::Char('/') => self.overlay = Overlay::Filter,
            KeyCode::Char('h' | '?') => self.overlay = Overlay::Help,
            // while a station loads behind the one that plays, Esc gives it up
            KeyCode::Esc if self.is_tuning() => return self.cancel_switch(),
            KeyCode::Esc => {
                self.list.filter.clear();
                self.list.reset();
            }
            // the list is what the background searches have found; one more runs while it is open
            KeyCode::Char('d') => {
                self.open_picker();
                return self.search_in_background(true);
            }
            KeyCode::Char('r') => {
                self.search = Search::Scanning;
                return vec![Command::Scan];
            }
            KeyCode::Char('c') => return self.check(false),
            KeyCode::Char('C') => return self.check(true),
            KeyCode::Enter => {
                return self.with_renderer(|app| {
                    // the station that is already playing (or starting, or being resumed) is not
                    // started again: the user is told on the status line, and nothing happens
                    if let Some(station) = app.list.selected_station()
                        && let Some(state) = app.already(station)
                    {
                        // the station that loads behind the one that plays: Enter does not wait
                        // for its buffer to fill
                        if state == Already::Starting
                            && let Playback::Switching(Switch {
                                incoming,
                                handover: None,
                                ..
                            }) = &app.playback
                            && let Some(live) = &incoming.live
                        {
                            live.release();
                            let text = format!("Going over to {} now", station.name);
                            app.info(text);
                            return Vec::new();
                        }
                        let text = format!("{} is already {}", station.name, state.word());
                        app.info(text);
                        return Vec::new();
                    }
                    if app.plays_in().is_some() {
                        // the stream has gone over already: the old station is only played out
                        app.info("Going over to the new station: wait a moment");
                        return Vec::new();
                    }
                    app.list
                        .selected_station()
                        .cloned()
                        .map(|station| app.start(station))
                        .into_iter()
                        .collect()
                });
            }
            // `p` pauses what plays and resumes what is paused. The space bar does nothing: it
            // felt like it started the highlighted station, not like a pause
            KeyCode::Char('p') => {
                // a station that was left paused has nothing loaded: it is started, from live
                if let Playback::Held(url) = &self.playback
                    && let Some(station) =
                        self.list.stations.iter().find(|s| s.url == *url).cloned()
                {
                    return self.with_renderer(|app| vec![app.start(station)]);
                }
                match self.playback {
                    // nothing to pause or resume yet
                    Playback::Starting { .. } => return Vec::new(),
                    Playback::Resuming => {
                        // a second resume would start the stream again while it is starting again
                        self.info("Already resuming");
                        return Vec::new();
                    }
                    _ => {}
                }
                let command = if self.is_playing() {
                    Command::Pause
                } else {
                    Command::Resume
                };
                return self.with_renderer(|app| {
                    // a resume shows "Resuming" next to the spinner, with the details staying
                    if command == Command::Resume && !matches!(app.playback, Playback::Switching(_))
                    {
                        app.playback = Playback::Resuming;
                    }
                    app.spinner_frame = 0;
                    vec![command]
                });
            }
            KeyCode::Char('s') => return self.with_renderer(|_| vec![Command::Stop]),
            KeyCode::Char('+' | '=') => {
                return self.with_renderer(|_| vec![Command::Volume(VOLUME_STEP)]);
            }
            KeyCode::Char('-' | '_') => {
                return self.with_renderer(|_| vec![Command::Volume(-VOLUME_STEP)]);
            }
            KeyCode::Char('m') => {
                let muted = self.playing.as_ref().and_then(|p| p.muted).unwrap_or(false);
                return self.with_renderer(|_| vec![Command::Mute(!muted)]);
            }
            _ => {}
        }
        Vec::new()
    }

    /// Starts a check of the selected station, or of all stations.
    fn check(&mut self, all: bool) -> Vec<Command> {
        if self.checking.is_some() {
            self.info("A check is already running");
            return Vec::new();
        }
        let stations: Vec<(usize, Station)> = if all {
            self.list
                .stations
                .iter()
                .cloned()
                .enumerate()
                .map(|(i, s)| (i + 1, s))
                .collect()
        } else {
            let visible = self.list.visible();
            match visible.get(self.list.selected) {
                Some(&i) => vec![(i + 1, self.list.stations[i].clone())],
                None => return Vec::new(),
            }
        };
        self.checking = Some((0, stations.len()));
        vec![Command::Check(stations)]
    }

    /// Runs `commands` only when a renderer is chosen; otherwise says what to do.
    /// Starts a station: from now on until it plays, the top block says it is loading.
    fn start(&mut self, station: Station) -> Command {
        // While one of our stations plays it goes on until the new station is ready. Something
        // else that plays (another input of the renderer, say) has nothing to hand over: the new
        // station starts afresh.
        let ours = self
            .playing
            .as_ref()
            .is_some_and(|p| p.station_url.is_some());
        if ours
            && self.is_playing()
            && !matches!(
                self.playback,
                Playback::Starting { .. } | Playback::Resuming
            )
        {
            self.station_state = SavedState::Playing;
            self.playback = Playback::Switching(Switch {
                incoming: Incoming {
                    name: station.name.clone(),
                    live: None,
                    buffer: None,
                },
                asked: std::time::Instant::now(),
                handover: None,
            });
            self.info(format!(
                "Loading {}: what plays goes on until it is ready",
                station.name
            ));
            return Command::Switch(station);
        }
        self.begin_loading(&station);
        Command::Play(station)
    }

    fn begin_loading(&mut self, station: &Station) {
        // a station that was loading behind the old one is given up: this one replaces both, and
        // its buffer is the main one
        self.playback = Playback::Starting {
            name: station.name.clone(),
            loading: None,
        };
        self.station_state = SavedState::Playing;
        self.spinner_frame = 0;
        // the buffer of the old station is of no interest now; the new one is shown when it
        // exists
        self.session = None;
        self.buffer = None;
        self.track = None;
    }

    /// Whether what the renderer has loaded is not ours: another input (an optical one, say) or
    /// an address that is neither a station of the playlist nor the stream of this program.
    fn is_foreign(&self, playing: &Playing) -> bool {
        let Some(uri) = playing.uri.as_deref().filter(|u| !u.is_empty()) else {
            return false;
        };
        if playing.state == TransportState::NoMediaPresent {
            return false;
        }
        let ours = playlist::find_by_url(&self.list.stations, uri).is_some()
            || url::Url::parse(uri)
                .is_ok_and(|u| u.path() == streamer_core::stream::wavrelay::STREAM_PATH);
        !ours
    }

    /// Starts the station that was started last, now that the renderer's state is known: unless
    /// the renderer is playing (it is not interrupted), or has something else of its own loaded
    /// (another input, another stream: it is left alone), or the station is not in the playlist
    /// any more.
    fn autostart(&mut self, url: &str, state: SavedState, playing: &Playing) -> Vec<Command> {
        let busy = playing.state.is_busy() || self.is_foreign(playing);
        let Some(index) = self.list.stations.iter().position(|s| s.url == url) else {
            return Vec::new();
        };
        let station = self.list.stations[index].clone();
        if busy || matches!(self.playback, Playback::Starting { .. }) {
            self.info(format!(
                "Not starting {}: the renderer is on something else",
                station.name
            ));
            return Vec::new();
        }
        // the list shows it, and the filter must not hide it
        self.list.select_index(index);
        match state {
            SavedState::Playing => {
                self.begin_loading(&station);
                vec![Command::AutoPlay(station)]
            }
            SavedState::Paused => {
                // the renderer is not touched: it would have to play the station to pause it
                self.playback = Playback::Held(station.url.clone());
                self.station_state = SavedState::Paused;
                self.info(format!("{} is paused: press p to play it", station.name));
                Vec::new()
            }
            SavedState::Stopped => {
                self.station_state = SavedState::Stopped;
                Vec::new()
            }
        }
    }

    fn with_renderer(&mut self, commands: impl FnOnce(&mut App) -> Vec<Command>) -> Vec<Command> {
        if self.active_renderer().is_none() {
            if self.search == Search::Idle {
                self.error("No renderer selected: press d to choose one, or r to search again");
            } else {
                self.info("Still searching for renderers...");
            }
            return Vec::new();
        }
        commands(self)
    }

    /// How often a search runs in the background while nothing else asks for one.
    const BACKGROUND_SCAN_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

    /// Whether the renderers are due to be looked for again in the background, and if so, marks
    /// the search as running. It adds to the list and takes nothing away, so renderers that were
    /// found stay known.
    pub fn background_scan_due(&mut self) -> bool {
        !self.search_in_background(false).is_empty()
    }

    /// A search in the background, unless one runs. `now` is for a key press; without it the
    /// search waits for its time.
    fn search_in_background(&mut self, now: bool) -> Vec<Command> {
        let waiting = !now && self.last_scan.elapsed() < Self::BACKGROUND_SCAN_EVERY;
        if self.active.is_none() || self.search != Search::Idle || waiting {
            return Vec::new();
        }
        self.search = Search::Merging;
        self.last_scan = std::time::Instant::now();
        vec![Command::Scan]
    }

    /// Whether a search for renderers is running now.
    pub fn is_searching(&self) -> bool {
        self.search != Search::Idle
    }

    fn open_picker(&mut self) {
        if self.renderers.is_empty() {
            if self.search == Search::Idle {
                self.error("No renderers found: press r to search again");
            } else {
                self.info("Still searching for renderers...");
            }
            return;
        }
        self.overlay = Overlay::Picker(self.active.unwrap_or(0));
    }

    fn on_picker_key(&mut self, key: KeyEvent, row: usize) -> Vec<Command> {
        let last = self.renderers.len().saturating_sub(1);
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.overlay = Overlay::Picker(row.saturating_sub(1))
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.overlay = Overlay::Picker((row + 1).min(last))
            }
            KeyCode::Esc | KeyCode::Char('q' | 'd') => self.overlay = Overlay::None,
            KeyCode::Enter => {
                self.overlay = Overlay::None;
                if self.active != Some(row) {
                    self.active = Some(row);
                    self.playing = None;
                    self.session = None;
                    // what was being started belonged to the renderer that was left; a station
                    // left paused is shown on the new one as well
                    if !matches!(self.playback, Playback::Held(_)) {
                        self.playback = Playback::Idle;
                    }
                }
                return vec![Command::Refresh];
            }
            _ => {}
        }
        Vec::new()
    }

    fn on_filter_key(&mut self, key: KeyEvent) {
        match key.code {
            // the list can be walked while typing: letters go to the filter, so only the
            // arrow keys move
            KeyCode::Up => self.list.move_selection(-1),
            KeyCode::Down => self.list.move_selection(1),
            KeyCode::PageUp => self.list.move_selection(-10),
            KeyCode::PageDown => self.list.move_selection(10),
            KeyCode::Enter => self.overlay = Overlay::None,
            KeyCode::Esc => {
                self.overlay = Overlay::None;
                self.list.filter.clear();
                self.list.reset();
            }
            KeyCode::Backspace => {
                self.list.filter.pop();
                self.list.reset();
            }
            KeyCode::Char(c) => {
                self.list.filter.push(c);
                self.list.reset();
            }
            _ => {}
        }
    }

    /// Handles an answer and returns what to do next.
    pub fn on_msg(&mut self, msg: Msg) -> Vec<Command> {
        if matches!(msg, Msg::Status { .. }) {
            self.refresh_in_flight = false;
        }
        match msg {
            Msg::Scanned(Ok(found)) if self.search == Search::Merging => {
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
            Msg::Scanned(Err(error)) if self.search == Search::Merging => {
                // nothing is wrong with the renderer in use: the list is what it was
                self.search = Search::Idle;
                tracing::debug!(%error, "tui: the search for other renderers failed");
            }
            Msg::Scanned(Ok(renderers)) => {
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
            Msg::Connected(Ok(renderer)) => {
                self.renderers = vec![*renderer];
                self.active = Some(0);
                // the others are looked for meanwhile, so that the list is whole when it is opened
                self.search = Search::Merging;
                self.last_scan = std::time::Instant::now();
                return vec![Command::Refresh, Command::Scan];
            }
            Msg::Connected(Err(error)) => {
                // not there (it is off, or has another address): search for it like for any
                let name = match std::mem::replace(&mut self.search, Search::Scanning) {
                    Search::Connecting(name) => name,
                    _ => String::new(),
                };
                tracing::debug!(%error, "the saved renderer was not found at its address");
                self.info(format!("{name} was not at its saved address: searching..."));
                return vec![Command::Scan];
            }
            Msg::Scanned(Err(error)) => {
                self.search = Search::Idle;
                self.error(format!("Search failed: {error}"));
            }
            Msg::Status { uuid, result } => {
                // an answer from a renderer that is no longer active is dropped
                if self.active_renderer().is_some_and(|r| r.uuid == uuid) {
                    match result {
                        Ok(playing)
                            if matches!(self.playback, Playback::Switching(_))
                                && self.playing.is_some() =>
                        {
                            // a station is loading behind the one that plays: the top block
                            // stays as it is, except for the volume, which can be changed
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
                        Ok(mut playing) => {
                            // Every station goes through the same stream, so the renderer
                            // reports the same address whatever is heard. The station that is
                            // heard is the one this program put in the stream.
                            if self.session.is_some()
                                && let Some(station) =
                                    self.last_started.as_deref().and_then(|url| {
                                        self.list.stations.iter().find(|s| s.url == url)
                                    })
                            {
                                playing.title = Some(station.name.clone());
                                playing.quality = station.description.clone();
                                playing.container = station.container.clone();
                                playing.station_url = Some(station.url.clone());
                            }
                            // the first time the renderer is heard from: start the station that
                            // was started last
                            let first = self.autostart.take();
                            let commands = first
                                .map(|(url, state)| self.autostart(&url, state, &playing))
                                .unwrap_or_default();
                            self.note_station_state(&playing);
                            self.playing = Some(playing);
                            // a station that was left paused is shown as paused
                            if let (Playback::Held(url), Some(playing)) =
                                (&self.playback, &mut self.playing)
                            {
                                playing.state = TransportState::Paused;
                                playing.station_url = Some(url.clone());
                            }
                            return commands;
                        }
                        Err(error) => self.error(format!("Cannot read the state: {error}")),
                    }
                }
            }
            Msg::Loading(live) => match &mut self.playback {
                // the buffer of the station that is loading behind the one that plays
                Playback::Switching(switch) => switch.incoming.live = Some(live),
                Playback::Starting { loading, .. } => *loading = Some(live),
                // a station that was given up meanwhile: its buffer is of no interest
                _ => {}
            },
            Msg::CheckProgress { done, total } => self.checking = Some((done, total)),
            Msg::Checked {
                updates,
                ok,
                failed,
                detail,
                saved,
            } => {
                self.checking = None;
                for (url, attributes) in &updates {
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
                    Err(error) => {
                        self.error(format!("{counts}, but the playlist was not saved: {error}"))
                    }
                }
                return vec![Command::Refresh];
            }
            Msg::CheckFailed(error) => {
                self.checking = None;
                self.error(format!("Cannot check: {error}"));
            }
            Msg::Playing {
                station,
                session,
                station_url,
            } => return self.apply_started(&station, session, station_url),
            Msg::PlayingDirect {
                station,
                station_url,
            } => {
                // whatever stream of ours there was is not needed any more
                self.session = None;
                return self.apply_switched(&station, station_url, "direct");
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
                // the renderer plays what it holds of the old station first: until then the top
                // block shows the station that is heard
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
                return self.apply_switched(&station, station_url, "immediate");
            }
            Msg::Stopped => {
                if let Playback::Held(url) = std::mem::take(&mut self.playback) {
                    self.last_started = Some(url);
                }
                self.station_state = SavedState::Stopped;
                self.session = None;
                self.info("Stopped");
                return vec![Command::Refresh];
            }
            Msg::Retrying { station } => self.info(format!(
                "{station} did not start: trying again (the renderer may have been asleep)"
            )),
            Msg::SwitchFailed { station, failure } => {
                // the new station did not come: what played goes on, and its buffer stays
                if matches!(self.playback, Playback::Switching(_)) {
                    self.playback = Playback::Idle;
                }
                self.error(match failure {
                    SwitchFailure::Station(error) => format!(
                        "Cannot start {station}: {error}. The station that was playing goes on"
                    ),
                    SwitchFailure::Renderer(error) => format!("Cannot start playback: {error}"),
                });
            }
            Msg::Done(done) => {
                if matches!(self.playback, Playback::Resuming) {
                    self.playback = Playback::Idle;
                }
                self.info(match done {
                    Done::Paused => "Paused".to_string(),
                    Done::Resumed => "Playing".to_string(),
                    Done::Volume(level) => format!("Volume {level}"),
                    Done::Muted(true) => "Muted".to_string(),
                    Done::Muted(false) => "Unmuted".to_string(),
                });
                return vec![Command::Refresh];
            }
            Msg::Failed(failure) => {
                // a station that was starting and failed has no buffer any more
                if matches!(
                    self.playback,
                    Playback::Starting { .. } | Playback::Resuming
                ) {
                    self.playback = Playback::Idle;
                }
                self.error(match failure {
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
                });
            }
        }
        Vec::new()
    }

    /// The renderer to use without asking: the one named on the command line, or the only one.
    fn choose_renderer(&self) -> Option<usize> {
        if let Some(hint) = &self.device_hint {
            return self.renderers.iter().position(|r| r.matches(hint));
        }
        (self.renderers.len() == 1).then_some(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use streamer_core::stream::live::LiveConfig;
    use streamer_core::stream::pcm::OutputFormat;
    use streamer_core::upnp::{Service, ServiceKind};

    /// A command that failed.
    fn failed(error: &str) -> Msg {
        Msg::Failed(Failure::Failed {
            action: Action::Play,
            error: error.to_string(),
        })
    }

    /// A start behind a station that plays that failed.
    fn switch_failed(error: &str) -> Msg {
        Msg::SwitchFailed {
            station: "Rock".to_string(),
            failure: SwitchFailure::Station(error.to_string()),
        }
    }

    /// Whether the buffer of the station that is starting is known already.
    fn is_loading_buffer(app: &App) -> bool {
        matches!(
            app.playback,
            Playback::Starting {
                loading: Some(_),
                ..
            }
        )
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn station(name: &str) -> Station {
        Station {
            name: name.to_string(),
            url: format!("http://example.org/{name}"),
            ..Station::default()
        }
    }

    fn renderer(name: &str, uuid: &str) -> Renderer {
        let service = Service {
            service_type: "urn:schemas-upnp-org:service:AVTransport:1".to_string(),
            kind: ServiceKind::AVTransport,
            version: 1,
            service_id: String::new(),
            scpd_url: "http://192.0.2.5/scpd".to_string(),
            control_url: "http://192.0.2.5/ctl".to_string(),
            event_sub_url: None,
        };
        Renderer {
            name: name.to_string(),
            model: None,
            uuid: uuid.to_string(),
            address: "192.0.2.5".to_string(),
            location: "http://192.0.2.5/desc.xml".to_string(),
            transport: streamer_core::upnp::AvTransport::new(&service, "192.0.2.5").unwrap(),
            volume: None,
            connection: None,
        }
    }

    fn app_with_renderer() -> App {
        let mut app = App::new(
            vec![station("Jazz"), station("Rock"), station("Jazz Live")],
            None,
        );
        app.on_msg(Msg::Scanned(Ok(vec![renderer("WiiM", "u1")])));
        app
    }

    #[test]
    fn the_only_renderer_is_chosen_and_refreshed() {
        let mut app = App::new(vec![station("A")], None);
        let next = app.on_msg(Msg::Scanned(Ok(vec![renderer("WiiM", "u1")])));
        assert_eq!(app.active, Some(0));
        assert_eq!(next, [Command::Refresh]);
        assert_eq!(app.search, Search::Idle);
    }

    #[test]
    fn several_renderers_open_the_picker() {
        let mut app = App::new(vec![station("A")], None);
        let next = app.on_msg(Msg::Scanned(Ok(vec![
            renderer("A", "u1"),
            renderer("B", "u2"),
        ])));
        assert!(next.is_empty());
        assert!(matches!(app.overlay, Overlay::Picker(_)) && app.active.is_none());
        app.on_key(key(KeyCode::Down));
        let next = app.on_key(key(KeyCode::Enter));
        assert_eq!(app.active, Some(1));
        assert_eq!(app.overlay, Overlay::None);
        assert_eq!(next, [Command::Refresh]);
    }

    fn last_station(name: &str) -> SavedStation {
        SavedStation {
            name: name.to_string(),
            url: station(name).url,
            state: SavedState::Playing,
        }
    }

    /// An app with a renderer, which was told to start `name` when the renderer is first heard.
    fn app_that_starts(name: &str) -> App {
        let mut app = App::new(
            vec![station("Jazz"), station("Rock"), station("Jazz Live")],
            None,
        )
        .with_saved_station(Some(last_station(name)), true);
        app.on_msg(Msg::Scanned(Ok(vec![renderer("WiiM", "u1")])));
        app
    }

    fn status(state: TransportState) -> Msg {
        Msg::Status {
            uuid: "u1".to_string(),
            result: Ok(Playing {
                state: state.clone(),
                ..Playing::default()
            }),
        }
    }

    #[test]
    fn the_station_that_was_started_last_starts_when_the_renderer_is_first_heard_from() {
        let mut app = app_that_starts("Rock");
        let commands = app.on_msg(status(TransportState::Stopped));
        assert_eq!(commands, [Command::AutoPlay(station("Rock"))]);
        // the top block says it loads, and the list has it selected
        assert_eq!(app.starting_name(), Some("Rock"));
        assert_eq!(app.list.selected, 1);
        // only once: the next state does not start it again
        assert!(app.on_msg(status(TransportState::Stopped)).is_empty());
    }

    #[test]
    fn a_note_about_a_start_that_is_tried_again_keeps_the_station_loading() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        assert_eq!(app.starting_name(), Some("Rock"));
        let next = app.on_msg(Msg::Retrying {
            station: "Rock".to_string(),
        });
        assert!(next.is_empty());
        assert_eq!(app.starting_name(), Some("Rock"), "still loading");
        let notice = app.notice.as_ref().unwrap();
        assert!(!notice.error && notice.text.contains("trying again"));
    }

    #[test]
    fn a_manual_start_is_not_an_automatic_one() {
        // only the start at launch is retried; Enter starts once and says so when it fails
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Down));
        assert_eq!(
            app.on_key(key(KeyCode::Enter)),
            [Command::Play(station("Rock"))]
        );
        let mut app = app_that_starts("Rock");
        assert_eq!(
            app.on_msg(status(TransportState::Stopped)),
            [Command::AutoPlay(station("Rock"))]
        );
        assert_eq!(
            app.starting_name(),
            Some("Rock"),
            "it shows loading meanwhile"
        );
    }

    #[test]
    fn nothing_is_started_when_the_renderer_is_playing_something() {
        for state in [TransportState::Playing, TransportState::Transitioning] {
            let mut app = app_that_starts("Rock");
            assert!(app.on_msg(status(state.clone())).is_empty(), "{state}");
            assert!(app.starting_name().is_none());
            let notice = app.notice.as_ref().unwrap();
            assert!(notice.text.contains("Not starting Rock"), "{}", notice.text);
        }
        // and not later either, when it stops: the chance was at the start
        let mut app = app_that_starts("Rock");
        app.on_msg(status(TransportState::Playing));
        assert!(app.on_msg(status(TransportState::Stopped)).is_empty());
    }

    #[test]
    fn a_station_that_is_not_in_the_playlist_any_more_is_not_started() {
        let mut app = App::new(vec![station("Jazz")], None)
            .with_saved_station(Some(last_station("Gone")), true);
        app.on_msg(Msg::Scanned(Ok(vec![renderer("WiiM", "u1")])));
        assert!(app.on_msg(status(TransportState::Stopped)).is_empty());
        assert!(app.starting_name().is_none());
    }

    #[test]
    fn without_autoplay_the_last_station_is_not_started() {
        let mut app = App::new(vec![station("Jazz"), station("Rock")], None)
            .with_saved_station(Some(last_station("Rock")), false);
        app.on_msg(Msg::Scanned(Ok(vec![renderer("WiiM", "u1")])));
        assert!(app.on_msg(status(TransportState::Stopped)).is_empty());
    }

    #[test]
    fn the_filter_does_not_hide_the_station_that_starts() {
        let mut app = App::new(vec![station("Jazz"), station("Rock")], None)
            .with_saved_station(Some(last_station("Rock")), true);
        app.list.filter = "jazz".to_string();
        app.on_msg(Msg::Scanned(Ok(vec![renderer("WiiM", "u1")])));
        app.on_msg(status(TransportState::Stopped));
        assert_eq!(app.list.filter, "");
        assert_eq!(
            app.list.selected_station().map(|s| s.name.as_str()),
            Some("Rock")
        );
    }

    #[test]
    fn a_status_of_another_renderer_does_not_start_the_station() {
        let mut app = app_that_starts("Rock");
        let other = Msg::Status {
            uuid: "someone-else".to_string(),
            result: Ok(Playing::default()),
        };
        assert!(app.on_msg(other).is_empty());
        // still waiting for the real renderer
        assert_eq!(
            app.on_msg(status(TransportState::Stopped)),
            [Command::AutoPlay(station("Rock"))]
        );
    }

    #[test]
    fn a_station_that_started_is_to_be_saved_once() {
        let mut app = app_with_renderer();
        assert_eq!(app.station_to_save(), None, "nothing started yet");
        app.last_started = Some(station("Rock").url);
        let saved = app.station_to_save().expect("the station that started");
        assert_eq!(
            (saved.name.as_str(), saved.url.as_str()),
            ("Rock", "http://example.org/Rock")
        );
        assert_eq!(app.station_to_save(), None, "saved: nothing more to do");
        // another one replaces it
        app.last_started = Some(station("Jazz").url);
        assert_eq!(app.station_to_save().unwrap().name, "Jazz");
    }

    #[test]
    fn the_station_the_file_already_says_is_not_written_again() {
        let mut app = App::new(vec![station("Rock")], None)
            .with_saved_station(Some(last_station("Rock")), true);
        app.last_started = Some(station("Rock").url);
        assert_eq!(app.station_to_save(), None);
    }

    fn saved(name: &str, uuid: &str) -> SavedRenderer {
        SavedRenderer {
            name: name.to_string(),
            uuid: uuid.to_string(),
            location: "http://192.0.2.5/desc.xml".to_string(),
        }
    }

    #[test]
    fn a_saved_renderer_is_looked_for_at_its_address_before_any_search() {
        let app = App::new(vec![station("A")], None)
            .with_saved_renderer(Some(saved("Living Room", "u1")));
        assert_eq!(app.search, Search::Connecting("Living Room".to_string()));
        assert_eq!(
            app.first_command(),
            Command::Connect(saved("Living Room", "u1"))
        );
        // nothing saved: search, as before
        let app = App::new(vec![station("A")], None).with_saved_renderer(None);
        assert_eq!(app.first_command(), Command::Scan);
    }

    #[test]
    fn a_renderer_asked_for_on_the_command_line_wins_over_the_saved_one() {
        let app = App::new(vec![station("A")], Some("wiim".to_string()))
            .with_saved_renderer(Some(saved("Living Room", "u1")));
        assert_eq!(app.search, Search::Scanning);
        assert_eq!(app.first_command(), Command::Scan);
    }

    #[test]
    fn the_saved_renderer_that_is_found_is_used_without_a_search_or_a_question() {
        let mut app = App::new(vec![station("A")], None)
            .with_saved_renderer(Some(saved("Living Room", "u1")));
        let next = app.on_msg(Msg::Connected(Ok(Box::new(renderer("Living Room", "u1")))));
        assert_eq!(next, [Command::Refresh, Command::Scan]);
        assert_eq!(app.active, Some(0));
        assert_eq!(app.overlay, Overlay::None);
        assert_eq!(app.search, Search::Merging);
        assert_eq!(app.active_renderer().unwrap().name, "Living Room");
    }

    #[test]
    fn a_saved_renderer_that_is_not_found_leads_to_a_search() {
        let mut app = App::new(vec![station("A")], None)
            .with_saved_renderer(Some(saved("Living Room", "u1")));
        let next = app.on_msg(Msg::Connected(Err(
            "the renderer did not answer".to_string()
        )));
        assert_eq!(next, [Command::Scan]);
        assert_eq!(app.search, Search::Scanning, "still searching");
        let notice = app.notice.as_ref().unwrap();
        assert!(notice.text.contains("Living Room") && notice.text.contains("searching"));
        // and the search then goes as it always did
        app.on_msg(Msg::Scanned(Ok(vec![renderer("Living Room", "u1")])));
        assert_eq!(app.active, Some(0));
    }

    #[test]
    fn the_renderer_in_use_is_to_be_saved_once_and_again_when_it_changes() {
        let mut app = App::new(vec![station("A")], None);
        assert_eq!(app.renderer_to_save(), None, "no renderer yet");
        app.on_msg(Msg::Scanned(Ok(vec![
            renderer("A", "u1"),
            renderer("B", "u2"),
        ])));
        assert_eq!(
            app.renderer_to_save(),
            None,
            "none chosen yet: the picker is open"
        );
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        let now = app.renderer_to_save().expect("the chosen renderer");
        assert_eq!((now.name.as_str(), now.uuid.as_str()), ("B", "u2"));
        assert_eq!(now.location, "http://192.0.2.5/desc.xml");
        assert_eq!(app.renderer_to_save(), None, "saved: nothing more to do");

        // the same device at another address (a search finds it again): saved again
        let mut moved = renderer("B", "u2");
        moved.location = "http://192.0.2.77/desc.xml".to_string();
        app.on_msg(Msg::Scanned(Ok(vec![renderer("A", "u1"), moved])));
        let now = app.renderer_to_save().expect("the new address");
        assert_eq!(now.location, "http://192.0.2.77/desc.xml");
        assert_eq!(app.renderer_to_save(), None);
    }

    #[test]
    fn what_the_file_already_says_is_not_written_again() {
        let mut app =
            App::new(vec![station("A")], None).with_saved_renderer(Some(saved("A", "u1")));
        app.on_msg(Msg::Connected(Ok(Box::new(renderer("A", "u1")))));
        assert_eq!(app.renderer_to_save(), None);
    }

    #[test]
    fn the_device_hint_picks_a_renderer() {
        let mut app = App::new(vec![station("A")], Some("wiim".to_string()));
        app.on_msg(Msg::Scanned(Ok(vec![
            renderer("Living Room", "u1"),
            renderer("WiiM Mini", "u2"),
        ])));
        assert_eq!(app.active, Some(1));
        assert_eq!(app.overlay, Overlay::None);
    }

    #[test]
    fn enter_plays_the_selected_station() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Down));
        let commands = app.on_key(key(KeyCode::Enter));
        assert_eq!(commands, [Command::Play(station("Rock"))]);
    }

    #[test]
    fn commands_need_a_renderer() {
        let mut app = App::new(vec![station("A")], None);
        app.search = Search::Idle;
        assert!(app.on_key(key(KeyCode::Enter)).is_empty());
        assert!(app.notice.as_ref().unwrap().error);
        assert!(app.on_key(key(KeyCode::Char('p'))).is_empty());
    }

    #[test]
    fn p_pauses_when_playing_and_resumes_otherwise() {
        let mut app = app_with_renderer();
        assert_eq!(app.on_key(key(KeyCode::Char('p'))), [Command::Resume]);
        app.playback = Playback::Idle; // the resume is over
        app.playing = Some(Playing {
            state: TransportState::Playing,
            ..Playing::default()
        });
        assert_eq!(app.on_key(key(KeyCode::Char('p'))), [Command::Pause]);
        // paused: p resumes
        app.playing = Some(Playing {
            state: TransportState::Paused,
            ..Playing::default()
        });
        assert_eq!(app.on_key(key(KeyCode::Char('p'))), [Command::Resume]);
    }

    #[test]
    fn the_space_bar_does_nothing() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Down));
        let selected = app.list.selected;
        // not while stopped, not while playing, and it never starts the highlighted station
        for state in [
            TransportState::Stopped,
            TransportState::Playing,
            TransportState::Paused,
        ] {
            app.playing = Some(Playing {
                state: state.clone(),
                ..Playing::default()
            });
            assert!(app.on_key(key(KeyCode::Char(' '))).is_empty(), "{state}");
        }
        assert_eq!(app.list.selected, selected);
        assert!(!app.is_loading());
        assert!(app.notice.is_none());
    }

    #[test]
    fn the_hint_for_p_follows_the_state() {
        let mut app = app_with_renderer();
        assert_eq!(app.pause_key_action(), "resume", "nothing plays yet");
        for (state, hint) in [
            (TransportState::Playing, "pause"),
            (TransportState::Paused, "resume"),
            (TransportState::Stopped, "resume"),
            (TransportState::Transitioning, "resume"),
        ] {
            app.playing = Some(Playing {
                state: state.clone(),
                ..Playing::default()
            });
            assert_eq!(app.pause_key_action(), hint, "{state}");
        }
    }

    #[test]
    fn volume_mute_and_stop_keys() {
        let mut app = app_with_renderer();
        assert_eq!(app.on_key(key(KeyCode::Char('+'))), [Command::Volume(1)]);
        assert_eq!(app.on_key(key(KeyCode::Char('-'))), [Command::Volume(-1)]);
        assert_eq!(app.on_key(key(KeyCode::Char('s'))), [Command::Stop]);
        assert_eq!(app.on_key(key(KeyCode::Char('m'))), [Command::Mute(true)]);
        app.playing = Some(Playing {
            muted: Some(true),
            ..Playing::default()
        });
        assert_eq!(app.on_key(key(KeyCode::Char('m'))), [Command::Mute(false)]);
    }

    #[test]
    fn the_filter_narrows_the_list_and_escape_clears_it() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Char('/')));
        assert_eq!(app.overlay, Overlay::Filter);
        for c in "jazz".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }
        assert_eq!(app.list.visible(), [0, 2]);
        app.on_key(key(KeyCode::Enter));
        assert_ne!(app.overlay, Overlay::Filter);
        app.on_key(key(KeyCode::Char('j')));
        assert_eq!(app.list.selected_station().unwrap().name, "Jazz Live");
        app.on_key(key(KeyCode::Esc));
        assert_eq!(app.list.visible().len(), 3);
    }

    #[test]
    fn the_arrow_keys_move_through_the_list_while_searching() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Char('/')));
        assert_eq!(app.overlay, Overlay::Filter);
        app.on_key(key(KeyCode::Down));
        assert_eq!(app.list.selected, 1);
        assert_eq!(app.overlay, Overlay::Filter, "still searching");
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Down));
        assert_eq!(app.list.selected, 2, "the end of the list holds");
        app.on_key(key(KeyCode::Up));
        assert_eq!(app.list.selected, 1);
        app.on_key(key(KeyCode::PageUp));
        assert_eq!(app.list.selected, 0, "the top of the list holds");
        assert_eq!(app.list.filter, "", "moving does not type anything");
    }

    #[test]
    fn the_arrow_keys_move_within_the_matches_of_the_search() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Char('/')));
        for c in "jazz".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }
        // two matches: Jazz and Jazz Live
        assert_eq!(app.list.selected_station().unwrap().name, "Jazz");
        app.on_key(key(KeyCode::Down));
        assert_eq!(app.list.selected_station().unwrap().name, "Jazz Live");
        app.on_key(key(KeyCode::Down));
        assert_eq!(
            app.list.selected_station().unwrap().name,
            "Jazz Live",
            "no more matches"
        );
        // the selected match is what Enter keeps and then plays
        app.on_key(key(KeyCode::Enter));
        assert_ne!(app.overlay, Overlay::Filter);
        assert_eq!(app.list.selected_station().unwrap().name, "Jazz Live");
        let commands = app.on_key(key(KeyCode::Enter));
        assert_eq!(commands, [Command::Play(station("Jazz Live"))]);
    }

    #[test]
    fn typing_again_starts_from_the_top_of_the_new_matches() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Char('/')));
        app.on_key(key(KeyCode::Char('j')));
        app.on_key(key(KeyCode::Down));
        assert_eq!(app.list.selected, 1);
        app.on_key(key(KeyCode::Char('a')));
        assert_eq!(app.list.selected, 0);
    }

    #[test]
    fn typing_in_the_filter_does_not_trigger_commands() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Char('/')));
        assert!(app.on_key(key(KeyCode::Char('s'))).is_empty());
        assert!(!app.should_quit);
        assert_eq!(app.list.filter, "s");
    }

    #[test]
    fn the_selection_stays_in_range() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Up));
        assert_eq!(app.list.selected, 0);
        app.on_key(key(KeyCode::End));
        assert_eq!(app.list.selected, 2);
        app.on_key(key(KeyCode::PageDown));
        assert_eq!(app.list.selected, 2);
    }

    #[test]
    fn status_of_another_renderer_is_ignored() {
        let mut app = app_with_renderer();
        let playing = Playing {
            state: TransportState::Playing,
            ..Playing::default()
        };
        app.on_msg(Msg::Status {
            uuid: "other".to_string(),
            result: Ok(playing.clone()),
        });
        assert!(app.playing.is_none());
        app.on_msg(Msg::Status {
            uuid: "u1".to_string(),
            result: Ok(playing.clone()),
        });
        assert_eq!(app.playing, Some(playing));
    }

    #[test]
    fn c_checks_the_selected_station_and_capital_c_all_of_them() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Down));
        let commands = app.on_key(key(KeyCode::Char('c')));
        assert_eq!(commands, [Command::Check(vec![(2, station("Rock"))])]);
        assert_eq!(app.checking, Some((0, 1)));

        let mut app = app_with_renderer();
        let commands = app.on_key(key(KeyCode::Char('C')));
        let Command::Check(all) = &commands[0] else {
            panic!("expected a check");
        };
        assert_eq!(all.len(), 3);
        assert_eq!(all[2].0, 3, "the numbers are those of the playlist");
        assert_eq!(app.checking, Some((0, 3)));
    }

    #[test]
    fn the_selection_of_a_filtered_list_keeps_its_playlist_number() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Char('/')));
        for c in "live".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }
        app.on_key(key(KeyCode::Enter));
        let commands = app.on_key(key(KeyCode::Char('c')));
        assert_eq!(commands, [Command::Check(vec![(3, station("Jazz Live"))])]);
    }

    #[test]
    fn only_one_check_runs_at_a_time() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Char('C')));
        assert!(app.on_key(key(KeyCode::Char('c'))).is_empty());
        assert!(app.on_key(key(KeyCode::Char('C'))).is_empty());
        assert_eq!(
            app.checking,
            Some((0, 3)),
            "the running check is not disturbed"
        );
    }

    #[test]
    fn progress_and_the_result_of_a_check_update_the_screen() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Char('C')));
        app.on_msg(Msg::CheckProgress { done: 2, total: 3 });
        assert_eq!(app.checking, Some((2, 3)));

        let jazz_url = station("Jazz").url;
        let next = app.on_msg(Msg::Checked {
            updates: vec![(
                jazz_url,
                vec![
                    (
                        "tvg-desc".to_string(),
                        "24-bit/96 kHz | ~1000 kbps".to_string(),
                    ),
                    ("x-container".to_string(), "Ogg FLAC".to_string()),
                    ("x-status".to_string(), "ok".to_string()),
                ],
            )],
            ok: 2,
            failed: 1,
            detail: None,
            saved: Ok(true),
        });
        assert_eq!(app.checking, None);
        assert_eq!(app.list.stations[0].container.as_deref(), Some("Ogg FLAC"));
        assert_eq!(
            app.list.stations[0].description.as_deref(),
            Some("24-bit/96 kHz | ~1000 kbps")
        );
        let notice = app.notice.as_ref().unwrap();
        assert!(!notice.error);
        assert!(notice.text.contains("Checked 3: 2 ok, 1 not readable"));
        assert!(notice.text.contains("Playlist updated"));
        assert_eq!(next, [Command::Refresh]);
    }

    #[test]
    fn a_playlist_that_cannot_be_saved_is_an_error_but_the_screen_is_still_updated() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Char('c')));
        app.on_msg(Msg::Checked {
            updates: vec![(
                station("Jazz").url,
                vec![("x-status".to_string(), "ok".to_string())],
            )],
            ok: 1,
            failed: 0,
            detail: None,
            saved: Err("permission denied".to_string()),
        });
        assert!(app.notice.as_ref().unwrap().error);
        assert!(
            app.notice
                .as_ref()
                .unwrap()
                .text
                .contains("permission denied")
        );
        assert_eq!(app.list.stations[0].status.as_deref(), Some("ok"));
        app.on_key(key(KeyCode::Char('c')));
        assert!(
            app.checking.is_some(),
            "a new check can start after a failure"
        );
    }

    /// A check of Jazz that found an Ogg FLAC stream that names its songs.
    fn checked_jazz() -> Checked {
        Checked {
            number: 1,
            station: station("Jazz"),
            result: Ok(streamer_core::stream::StreamInfo {
                url: station("Jazz").url,
                container: streamer_core::stream::Container::OggFlac,
                content_type: None,
                sample_rate: Some(96_000),
                channels: Some(2),
                bits_per_sample: Some(24),
                bitrate_kbps: None,
                track: Some(TrackInfo {
                    artist: Some("A".to_string()),
                    title: Some("B".to_string()),
                    ..TrackInfo::default()
                }),
            }),
        }
    }

    #[test]
    fn a_check_that_found_nothing_is_told_as_the_reason() {
        let checked = Checked {
            result: Err(streamer_core::stream::StreamError::Timeout),
            ..checked_jazz()
        };
        let line = describe_check(&checked);
        assert!(line.starts_with("Jazz: "), "{line}");
        assert!(!line.contains("song information"), "{line}");
    }

    #[test]
    fn the_status_line_gives_what_a_check_of_one_station_found() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Char('c')));
        app.on_msg(Msg::Checked {
            updates: vec![],
            ok: 1,
            failed: 0,
            detail: Some(checked_jazz()),
            saved: Ok(true),
        });
        let notice = app.notice.as_ref().unwrap();
        assert_eq!(
            notice.text,
            "Jazz: 24-bit/96 kHz, Ogg FLAC, song information: yes (A – B). Playlist updated"
        );
        assert!(!notice.error);
    }

    #[test]
    fn a_check_that_cannot_start_frees_the_keys() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Char('C')));
        app.on_msg(Msg::CheckFailed("no TLS".to_string()));
        assert_eq!(app.checking, None);
        assert!(app.notice.as_ref().unwrap().error);
    }

    #[test]
    fn pressing_enter_starts_the_loading_state_until_the_station_plays() {
        let mut app = app_with_renderer();
        assert!(!app.is_loading());
        app.on_key(key(KeyCode::Down));
        let commands = app.on_key(key(KeyCode::Enter));
        assert_eq!(commands, [Command::Play(station("Rock"))]);
        assert_eq!(app.starting_name(), Some("Rock"));
        assert!(app.is_loading());
        // the spinner advances only while loading
        app.tick_spinner();
        app.tick_spinner();
        assert_eq!(app.spinner_frame, 2);
    }

    #[test]
    fn a_new_start_begins_the_spinner_at_the_first_frame() {
        let mut app = app_with_renderer();
        app.spinner_frame = 7;
        app.on_key(key(KeyCode::Enter));
        assert_eq!(app.spinner_frame, 0);
    }

    #[test]
    fn loading_ends_when_the_station_plays_fails_or_is_stopped() {
        for end in 0..3 {
            let mut app = app_with_renderer();
            app.on_key(key(KeyCode::Enter));
            assert!(app.is_loading());
            match end {
                0 => {
                    // the playback is a real relay-less one made by the main loop; the message
                    // for a failure and for a stop are enough to check here
                    app.on_msg(failed("boom"));
                }
                1 => {
                    app.on_msg(Msg::Stopped);
                }
                _ => {
                    app.on_key(key(KeyCode::Esc));
                    app.clear_playback();
                }
            }
            assert!(!app.is_loading(), "case {end}");
        }
    }

    #[test]
    fn a_renderer_that_reports_loading_counts_as_loading() {
        let mut app = app_with_renderer();
        app.playing = Some(Playing {
            state: TransportState::Transitioning,
            ..Playing::default()
        });
        assert!(app.is_loading());
        app.playing = Some(Playing {
            state: TransportState::Playing,
            ..Playing::default()
        });
        assert!(!app.is_loading());
    }

    #[test]
    fn enter_without_a_renderer_does_not_start_loading() {
        let mut app = App::new(vec![station("A")], None);
        app.search = Search::Idle;
        app.on_key(key(KeyCode::Enter));
        assert!(!app.is_loading());
    }

    #[test]
    fn p_to_resume_shows_resuming_until_it_is_done() {
        let mut app = app_with_renderer();
        app.playing = Some(Playing {
            state: TransportState::Paused,
            ..Playing::default()
        });
        assert_eq!(app.on_key(key(KeyCode::Char('p'))), [Command::Resume]);
        assert!(app.is_resuming());
        assert!(app.is_loading(), "so that the spinner turns");
        assert!(app.starting_name().is_none(), "this is not a new station");
        // the command is done: Resuming goes away
        app.on_msg(Msg::Done(Done::Resumed));
        assert!(!app.is_resuming() && !app.is_loading());
    }

    #[test]
    fn p_to_pause_is_not_a_loading_state() {
        let mut app = app_with_renderer();
        app.playing = Some(Playing {
            state: TransportState::Playing,
            ..Playing::default()
        });
        assert_eq!(app.on_key(key(KeyCode::Char('p'))), [Command::Pause]);
        assert!(!app.is_resuming() && !app.is_loading());
    }

    #[test]
    fn a_failed_resume_ends_the_resuming_state() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Char('p')));
        assert!(app.is_resuming());
        app.on_msg(failed("no"));
        assert!(!app.is_resuming());
    }

    #[test]
    fn nothing_resumes_without_a_renderer() {
        let mut app = App::new(vec![station("A")], None);
        app.search = Search::Idle;
        assert!(app.on_key(key(KeyCode::Char('p'))).is_empty());
        assert!(!app.is_resuming());
    }

    #[test]
    fn p_does_nothing_while_a_station_is_starting() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Enter));
        assert!(app.starting_name().is_some());
        assert!(app.on_key(key(KeyCode::Char('p'))).is_empty());
        assert!(!app.is_resuming());
    }

    /// An app whose renderer plays the station with this name.
    fn playing_station(name: &str) -> App {
        let mut app = app_with_renderer();
        app.playing = Some(Playing {
            state: TransportState::Playing,
            station_url: Some(station(name).url),
            ..Playing::default()
        });
        app
    }

    #[test]
    fn enter_on_the_station_that_is_playing_does_nothing_and_says_so_on_the_status_line() {
        let mut app = playing_station("Jazz");
        // the selected row is Jazz
        assert_eq!(app.list.selected_station().unwrap().name, "Jazz");
        let commands = app.on_key(key(KeyCode::Enter));
        assert!(commands.is_empty(), "nothing is sent to the renderer");
        assert!(
            app.starting_name().is_none() && !app.is_loading(),
            "and nothing starts loading"
        );
        let notice = app.notice.as_ref().expect("the user is told");
        assert_eq!(notice.text, "Jazz is already playing");
        assert!(!notice.error, "it is information, not a failure");
        // the buffer and the relay of the playing station are left alone
        assert_eq!(app.playing.as_ref().unwrap().state, TransportState::Playing);
    }

    #[test]
    fn enter_on_another_station_loads_it_behind_the_one_that_plays() {
        let mut app = playing_station("Jazz");
        app.on_key(key(KeyCode::Down));
        let commands = app.on_key(key(KeyCode::Enter));
        assert_eq!(commands, [Command::Switch(station("Rock"))]);
        // the top block goes on showing what plays: nothing is "starting"
        assert!(app.starting_name().is_none() && !app.is_loading());
        assert_eq!(app.incoming().unwrap().name, "Rock");
        assert_eq!(app.playing.as_ref().unwrap().state, TransportState::Playing);
    }

    #[test]
    fn enter_on_a_station_that_is_loading_behind_says_so() {
        let mut app = playing_station("Jazz");
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        assert!(app.on_key(key(KeyCode::Enter)).is_empty());
        assert_eq!(
            app.notice.as_ref().unwrap().text,
            "Rock is already starting"
        );
    }

    #[test]
    fn the_new_station_failing_leaves_the_one_that_plays_alone() {
        let mut app = playing_station("Jazz");
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        assert!(app.on_msg(switch_failed("Cannot start Rock")).is_empty());
        assert!(app.incoming().is_none());
        assert!(app.notice.as_ref().unwrap().error);
        assert_eq!(app.playing.as_ref().unwrap().state, TransportState::Playing);
    }

    #[test]
    fn stopping_ends_a_station_that_is_loading_behind() {
        let mut app = playing_station("Jazz");
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        app.on_msg(Msg::Stopped);
        assert!(app.incoming().is_none());
    }

    #[test]
    fn enter_on_a_paused_or_stopped_station_starts_it_again() {
        for state in [
            TransportState::Paused,
            TransportState::Stopped,
            TransportState::NoMediaPresent,
        ] {
            let mut app = playing_station("Jazz");
            app.playing.as_mut().unwrap().state = state.clone();
            let commands = app.on_key(key(KeyCode::Enter));
            assert_eq!(commands, [Command::Play(station("Jazz"))], "{state}");
        }
    }

    #[test]
    fn enter_on_the_station_that_is_starting_or_resuming_does_nothing_either() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Enter));
        assert_eq!(app.starting_name(), Some("Jazz"));
        // pressed again while it loads
        assert!(app.on_key(key(KeyCode::Enter)).is_empty());
        assert_eq!(
            app.notice.as_ref().unwrap().text,
            "Jazz is already starting"
        );

        let mut app = playing_station("Jazz");
        app.playing.as_mut().unwrap().state = TransportState::Paused;
        app.on_key(key(KeyCode::Char('p')));
        assert!(app.is_resuming());
        assert!(app.on_key(key(KeyCode::Enter)).is_empty());
        assert_eq!(
            app.notice.as_ref().unwrap().text,
            "Jazz is already resuming"
        );
    }

    #[test]
    fn a_station_that_is_not_in_the_playlist_does_not_block_enter() {
        // the renderer plays something else (not a station of the list): no row matches
        let mut app = app_with_renderer();
        app.playing = Some(Playing {
            state: TransportState::Playing,
            station_url: None,
            ..Playing::default()
        });
        assert_eq!(
            app.on_key(key(KeyCode::Enter)),
            [Command::Play(station("Jazz"))]
        );
    }

    #[test]
    fn the_message_goes_away_with_the_next_key() {
        let mut app = playing_station("Jazz");
        app.on_key(key(KeyCode::Enter));
        assert!(app.notice.is_some());
        app.on_key(key(KeyCode::Down));
        assert!(app.notice.is_none());
    }

    #[test]
    fn a_second_press_of_p_while_resuming_does_not_start_a_second_resume() {
        // seen in a log: two presses 2 seconds apart started the stream twice
        let mut app = playing_station("Jazz");
        app.playing.as_mut().unwrap().state = TransportState::Paused;
        assert_eq!(app.on_key(key(KeyCode::Char('p'))), [Command::Resume]);
        assert!(app.is_resuming());
        assert!(app.on_key(key(KeyCode::Char('p'))).is_empty());
        assert!(app.on_key(key(KeyCode::Char('p'))).is_empty());
        assert!(app.is_resuming(), "the first resume goes on");
        // told on the status line, as information
        // (the notice goes away with the next key, so look at it right after a press)
        app.on_key(key(KeyCode::Char('p')));
        assert_eq!(app.notice.as_ref().unwrap().text, "Already resuming");
        assert!(!app.notice.as_ref().unwrap().error);
        // when it is done, p works again
        app.on_msg(Msg::Done(Done::Resumed));
        assert!(!app.is_resuming());
    }

    #[test]
    fn starting_a_station_clears_the_song_of_the_old_one() {
        let mut app = playing_station("Jazz");
        app.playing.as_mut().unwrap().state = TransportState::Stopped;
        app.track = Some(TrackInfo {
            title: Some("Old Song".to_string()),
            ..TrackInfo::default()
        });
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        assert!(app.track.is_none());
    }

    #[test]
    fn the_song_of_the_station_that_plays_stays_while_another_loads() {
        let mut app = playing_station("Jazz");
        app.track = Some(TrackInfo {
            title: Some("Old Song".to_string()),
            ..TrackInfo::default()
        });
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        assert!(app.track.is_some());
    }

    /// A station's buffer that nothing fills.
    fn a_live() -> Arc<Live> {
        Arc::new(Live::detached(LiveConfig::new(
            OutputFormat::HI_RES,
            std::time::Duration::from_secs(1),
        )))
    }

    /// A stream that is played to a renderer that is not there. It must stay alive.
    async fn a_session() -> Arc<PcmSession> {
        Arc::new(PcmSession::detached(a_live()).await)
    }

    #[tokio::test]
    async fn through_the_stream_what_the_renderer_reports_is_never_the_song() {
        let mut app = app_with_renderer();
        app.session = Some(a_session().await);
        // the renderer says what it was told: the name of the stream, as a title
        app.playing = Some(Playing {
            state: TransportState::Playing,
            track: Some(TrackInfo {
                title: Some("Cacofone".to_string()),
                ..TrackInfo::default()
            }),
            ..Playing::default()
        });
        // the station names no song: nothing is shown
        app.track = None;
        assert!(app.current_track().is_none(), "the echo is not a song");
        app.track = Some(TrackInfo::default());
        assert!(app.current_track().is_none());
        // the stream has one: that is the song
        app.track = Some(TrackInfo {
            title: Some("Hold Me Now".to_string()),
            ..TrackInfo::default()
        });
        assert_eq!(
            app.current_track().unwrap().title.as_deref(),
            Some("Hold Me Now")
        );
    }

    #[test]
    fn the_buffer_is_taken_as_soon_as_the_station_loads() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Enter));
        assert!(app.starting_name().is_some() && !is_loading_buffer(&app));
        let next = app.on_msg(Msg::Loading(a_live()));
        assert!(next.is_empty());
        assert!(
            is_loading_buffer(&app),
            "so its buffer can be shown at once"
        );
        assert!(
            app.is_loading() && app.starting_name().is_some(),
            "and it is still starting"
        );
    }

    #[tokio::test]
    async fn starting_another_station_drops_the_session_of_the_old_one() {
        let mut app = app_with_renderer();
        app.session = Some(a_session().await);
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        assert!(app.session.is_none());
        assert!(app.buffer.is_none());
    }

    #[test]
    fn a_station_that_fails_to_start_leaves_no_buffer() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Enter));
        app.on_msg(Msg::Loading(a_live()));
        app.on_msg(failed("the renderer would not play"));
        assert!(app.starting_name().is_none());
        assert!(!is_loading_buffer(&app));
    }

    #[tokio::test]
    async fn another_failure_does_not_take_the_stream_of_a_station_that_plays() {
        let mut app = app_with_renderer();
        app.session = Some(a_session().await);
        // nothing is starting: a failed volume change, say
        app.on_msg(failed("cannot set the volume"));
        assert!(app.session.is_some());
    }

    #[test]
    fn a_start_that_replaces_a_loading_one_makes_its_own_buffer_the_main_one() {
        let mut app = playing_station("Jazz");
        app.on_key(key(KeyCode::Down));
        assert_eq!(
            app.on_key(key(KeyCode::Enter)),
            [Command::Switch(station("Rock"))]
        );
        // the renderer stopped playing meanwhile: another station is chosen
        app.playing.as_mut().unwrap().state = TransportState::Transitioning;
        app.on_key(key(KeyCode::Down));
        let commands = app.on_key(key(KeyCode::Enter));
        assert_eq!(commands, [Command::Play(station("Jazz Live"))]);
        assert!(app.incoming().is_none(), "nothing loads behind any more");
        app.on_msg(Msg::Loading(a_live()));
        assert!(is_loading_buffer(&app), "its buffer is the main one");
    }

    #[test]
    fn the_buffer_that_arrives_while_loading_behind_is_the_new_ones() {
        let mut app = playing_station("Jazz");
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        app.on_msg(Msg::Loading(a_live()));
        assert!(app.incoming().unwrap().live.is_some());
        assert!(!is_loading_buffer(&app), "the playing one is not replaced");
    }

    fn switched(heard_in: std::time::Duration) -> Msg {
        Msg::Switched {
            station: "Rock".to_string(),
            station_url: station("Rock").url,
            heard_at: std::time::Instant::now() + heard_in,
            lag: heard_in,
            lag_samples: 5,
        }
    }

    /// An app that plays Jazz and has been asked for Rock.
    fn tuning() -> App {
        let mut app = playing_station("Jazz");
        app.list.stations.push(station("Rock"));
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        app
    }

    #[test]
    fn renderers_found_after_a_direct_connection_are_added_and_the_active_one_stays() {
        let mut app = App::new(vec![station("A")], None);
        app.on_msg(Msg::Connected(Ok(Box::new(renderer("Living Room", "u1")))));
        assert_eq!(app.renderers.len(), 1);
        let next = app.on_msg(Msg::Scanned(Ok(vec![
            renderer("WiiM", "u2"),
            renderer("Living Room", "u1"),
        ])));
        assert!(next.is_empty());
        assert_eq!(app.renderers.len(), 2, "the Marantz is not listed twice");
        assert_eq!(app.active, Some(0));
        assert_eq!(app.active_renderer().unwrap().uuid, "u1");
        // a search that finds nothing, or fails, takes nothing away
        app.search = Search::Merging;
        app.on_msg(Msg::Scanned(Err("no network".to_string())));
        assert_eq!(app.renderers.len(), 2);
        assert!(app.notice.is_none() || !app.notice.as_ref().unwrap().error);
    }

    #[test]
    fn d_opens_the_list_and_searches_again_in_the_background() {
        let mut app = App::new(vec![station("A")], None);
        app.on_msg(Msg::Connected(Ok(Box::new(renderer("Living Room", "u1")))));
        app.on_msg(Msg::Scanned(Ok(vec![renderer("WiiM", "u2")])));
        assert!(!app.is_searching());
        let commands = app.on_key(key(KeyCode::Char('d')));
        assert!(
            matches!(app.overlay, Overlay::Picker(_)),
            "the known renderers are listed at once"
        );
        assert_eq!(app.renderers.len(), 2);
        assert_eq!(commands, [Command::Scan]);
        assert!(app.is_searching());
        // a second press while it runs does not start another
        app.on_key(key(KeyCode::Esc));
        assert!(app.on_key(key(KeyCode::Char('d'))).is_empty());
        // what it finds is added to the open list
        app.on_msg(Msg::Scanned(Ok(vec![renderer("Kitchen", "u3")])));
        assert_eq!(app.renderers.len(), 3);
    }

    #[test]
    fn the_renderers_are_looked_for_again_now_and_then_without_losing_any() {
        let mut app = App::new(vec![station("A")], None);
        app.on_msg(Msg::Connected(Ok(Box::new(renderer("Living Room", "u1")))));
        app.on_msg(Msg::Scanned(Ok(vec![renderer("WiiM", "u2")])));
        assert!(!app.background_scan_due(), "not yet: one just ran");
        app.last_scan -= std::time::Duration::from_secs(61);
        assert!(app.background_scan_due());
        assert!(!app.background_scan_due(), "one runs: not another");
        // this time the WiiM does not answer: it stays known
        app.on_msg(Msg::Scanned(Ok(vec![])));
        assert_eq!(app.renderers.len(), 2);
    }

    #[test]
    fn a_renderer_found_at_another_address_is_known_by_the_new_one() {
        let mut app = App::new(vec![station("A")], None);
        app.on_msg(Msg::Connected(Ok(Box::new(renderer("Living Room", "u1")))));
        app.on_msg(Msg::Scanned(Ok(vec![renderer("WiiM", "u2")])));
        let mut moved = renderer("WiiM", "u2");
        moved.address = "192.168.0.99".to_string();
        app.search = Search::Merging;
        app.on_msg(Msg::Scanned(Ok(vec![moved])));
        assert_eq!(app.renderers[1].address, "192.168.0.99");
        assert_eq!(app.renderers.len(), 2);
    }

    #[tokio::test]
    async fn a_station_given_to_the_renderer_as_it_is_ends_the_stream_of_ours() {
        let mut app = tuning();
        app.session = Some(a_session().await);
        app.on_msg(Msg::PlayingDirect {
            station: "Rock".to_string(),
            station_url: station("Rock").url,
        });
        assert!(app.session.is_none());
        assert!(app.incoming().is_none() && app.plays_in().is_none());
        assert_eq!(app.last_started, Some(station("Rock").url));
    }

    #[test]
    fn the_whole_block_stays_the_old_station_until_the_new_one_is_heard() {
        let mut app = tuning();
        app.on_msg(switched(std::time::Duration::from_secs(60)));
        assert!(
            app.plays_in().is_some() && app.incoming().is_some(),
            "not yet"
        );
        assert!(!app.is_tuning(), "the stream has gone over already");
        assert!(app.plays_in().unwrap() > std::time::Duration::from_secs(50));
        assert_ne!(app.last_started, Some(station("Rock").url));
        // the time has come: the whole block changes at once
        let Playback::Switching(switch) = &mut app.playback else {
            panic!("a station is loading behind");
        };
        switch.handover.as_mut().unwrap().at -= std::time::Duration::from_secs(120);
        app.tick_spinner();
        assert!(app.incoming().is_none() && app.plays_in().is_none());
        assert_eq!(app.last_started, Some(station("Rock").url));
        assert!(app.refresh_wanted, "the renderer is read again at once");
    }

    #[test]
    fn a_time_that_has_passed_shows_the_new_station_at_once() {
        let mut app = tuning();
        app.on_msg(Msg::Switched {
            station: "Rock".to_string(),
            station_url: station("Rock").url,
            heard_at: std::time::Instant::now() - std::time::Duration::from_secs(1),
            lag: std::time::Duration::ZERO,
            lag_samples: 0,
        });
        assert!(app.plays_in().is_none() && app.incoming().is_none());
        assert_eq!(app.last_started, Some(station("Rock").url));
    }

    #[tokio::test]
    async fn the_renderers_constant_address_never_brings_the_old_station_back() {
        let mut app = tuning();
        app.session = Some(a_session().await);
        app.on_msg(switched(std::time::Duration::ZERO));
        // the renderer reports the same address of the stream whatever is heard
        app.on_msg(status_of(
            TransportState::Playing,
            "http://h:1/stream.wav",
            40,
        ));
        let shown = app.playing.as_ref().unwrap();
        assert_eq!(shown.title.as_deref(), Some(station("Rock").name.as_str()));
        assert_eq!(
            shown.station_url.as_deref(),
            Some(station("Rock").url.as_str())
        );
    }

    #[test]
    fn esc_gives_up_the_station_that_loads_and_the_old_one_goes_on() {
        let mut app = tuning();
        assert!(app.is_tuning());
        let commands = app.on_key(key(KeyCode::Esc));
        assert_eq!(commands, [Command::CancelSwitch]);
        assert!(app.incoming().is_none());
        assert_ne!(app.last_started, Some(station("Rock").url));
        assert!(!app.notice.as_ref().unwrap().error);
        // with nothing loading, Esc is for the filter again
        assert!(app.on_key(key(KeyCode::Esc)).is_empty());
    }

    #[test]
    fn enter_on_the_station_that_loads_goes_over_without_waiting_for_its_buffer() {
        let mut app = tuning();
        let live = a_live();
        app.on_msg(Msg::Loading(Arc::clone(&live)));
        let commands = app.on_key(key(KeyCode::Enter));
        assert!(commands.is_empty());
        assert!(app.is_tuning());
        assert!(
            app.notice.as_ref().unwrap().text.contains("Going over"),
            "{:?}",
            app.notice
        );
    }

    #[test]
    fn enter_on_a_third_station_starts_loading_that_one_instead() {
        let mut app = tuning();
        app.on_key(key(KeyCode::Down));
        let commands = app.on_key(key(KeyCode::Enter));
        assert_eq!(commands, [Command::Switch(station("Jazz Live"))]);
        assert_eq!(app.incoming().unwrap().name, station("Jazz Live").name);
    }

    #[test]
    fn enter_while_the_stream_goes_over_is_asked_to_wait() {
        let mut app = tuning();
        app.on_msg(switched(std::time::Duration::from_secs(60)));
        app.on_key(key(KeyCode::Down));
        assert!(app.on_key(key(KeyCode::Enter)).is_empty());
        assert!(app.plays_in().is_some());
    }

    #[test]
    fn pause_and_stop_still_act_while_a_station_loads_or_goes_over() {
        let mut app = tuning();
        assert_eq!(app.on_key(key(KeyCode::Char('p'))), [Command::Pause]);
        assert_eq!(app.on_key(key(KeyCode::Char('s'))), [Command::Stop]);
        app.on_msg(switched(std::time::Duration::from_secs(60)));
        assert_eq!(app.on_key(key(KeyCode::Char('s'))), [Command::Stop]);
    }

    fn status_of(state: TransportState, uri: &str, volume: u8) -> Msg {
        Msg::Status {
            uuid: "u1".to_string(),
            result: Ok(Playing {
                state: state.clone(),
                uri: Some(uri.to_string()),
                volume: Some(volume),
                ..Playing::default()
            }),
        }
    }

    #[test]
    fn what_the_renderer_reports_does_not_change_the_top_block_while_a_station_loads_behind() {
        let mut app = playing_station("Jazz");
        app.playing.as_mut().unwrap().quality = Some("16-bit/44.1 kHz".to_string());
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        // the renderer already reports the new address, which is not known yet, and a state
        // in between
        app.on_msg(status_of(
            TransportState::Transitioning,
            "http://192.0.2.1:1/new.flac",
            40,
        ));
        let shown = app.playing.as_ref().unwrap();
        assert_eq!(shown.state, TransportState::Playing);
        assert_eq!(shown.quality.as_deref(), Some("16-bit/44.1 kHz"));
        assert!(
            shown.station_url.is_some(),
            "the station that plays is still marked"
        );
        assert_eq!(shown.volume, Some(40), "the volume is still read");
        // when the station that loaded is given up, the renderer is shown as it is again
        app.on_msg(switch_failed("no"));
        app.on_msg(status_of(
            TransportState::Stopped,
            "http://192.0.2.1:1/new.flac",
            40,
        ));
        assert_eq!(app.playing.as_ref().unwrap().state, TransportState::Stopped);
    }

    #[test]
    fn a_renderer_that_stops_while_a_station_loads_behind_is_an_error() {
        for state in [TransportState::Stopped, TransportState::NoMediaPresent] {
            let mut app = playing_station("Jazz");
            app.on_key(key(KeyCode::Down));
            app.on_key(key(KeyCode::Enter));
            app.on_msg(status_of(state.clone(), "http://192.0.2.1:1/x.flac", 40));
            assert!(app.notice.as_ref().unwrap().error, "{state}");
            assert!(app.incoming().is_some(), "the switch goes on");
            assert_eq!(app.playing.as_ref().unwrap().state, TransportState::Playing);
            app.on_msg(switch_failed("no"));
            assert!(app.incoming().is_none());
        }
    }

    #[test]
    fn the_song_comes_from_the_relay_or_else_from_what_the_renderer_reports() {
        let mut app = app_with_renderer();
        assert!(app.current_track().is_none());
        app.playing = Some(Playing {
            state: TransportState::Playing,
            track: Some(TrackInfo {
                title: Some("Reported".to_string()),
                ..TrackInfo::default()
            }),
            ..Playing::default()
        });
        assert_eq!(
            app.current_track().unwrap().title.as_deref(),
            Some("Reported")
        );
        app.track = Some(TrackInfo {
            title: Some("From the relay".to_string()),
            ..TrackInfo::default()
        });
        assert_eq!(
            app.current_track().unwrap().title.as_deref(),
            Some("From the relay")
        );
        // a song with nothing in it is none
        app.track = Some(TrackInfo::default());
        assert_eq!(
            app.current_track().unwrap().title.as_deref(),
            Some("Reported")
        );
    }

    #[test]
    fn the_help_box_opens_and_closes_and_takes_every_other_key() {
        for open in ['h', '?'] {
            let mut app = app_with_renderer();
            let selected = app.list.selected;
            assert!(app.on_key(key(KeyCode::Char(open))).is_empty());
            assert_eq!(app.overlay, Overlay::Help);
            assert_eq!(app.list.selected, selected);
            for close in [KeyCode::Char('h'), KeyCode::Char('?'), KeyCode::Esc] {
                app.overlay = Overlay::Help;
                assert!(app.on_key(key(close)).is_empty());
                assert_ne!(app.overlay, Overlay::Help, "{close:?}");
            }
        }
        // nothing happens behind the box
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Char('h')));
        for code in [
            KeyCode::Char('p'),
            KeyCode::Char('s'),
            KeyCode::Char('+'),
            KeyCode::Char('d'),
            KeyCode::Char('/'),
            KeyCode::Char('j'),
            KeyCode::Enter,
        ] {
            assert!(app.on_key(key(code)).is_empty(), "{code:?}");
        }
        assert_eq!(app.overlay, Overlay::Help);
        assert_eq!(app.overlay, Overlay::Help);
        assert_eq!(app.list.selected, 0);
        // but it can be quit
        app.on_key(key(KeyCode::Char('q')));
        assert!(app.should_quit);
        let mut app = app_with_renderer();
        app.overlay = Overlay::Help;
        app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(app.should_quit);
    }

    #[test]
    fn h_is_typed_into_the_filter_and_does_nothing_in_the_picker() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Char('/')));
        app.on_key(key(KeyCode::Char('h')));
        assert_ne!(app.overlay, Overlay::Help);
        assert_eq!(app.list.filter, "h");
        let mut app = app_with_renderer();
        app.overlay = Overlay::Picker(0);
        app.on_key(key(KeyCode::Char('h')));
        assert_ne!(app.overlay, Overlay::Help);
    }

    #[test]
    fn a_station_chosen_while_another_input_plays_starts_afresh() {
        // the renderer plays its optical input: nothing of ours, so nothing loads behind it
        let mut app = app_with_renderer();
        app.playing = Some(Playing {
            state: TransportState::Playing,
            uri: Some("http://127.0.0.1:8015/analoginput/analog/analog/0/opticalin1".to_string()),
            ..Playing::default()
        });
        let commands = app.on_key(key(KeyCode::Enter));
        assert!(
            matches!(commands.as_slice(), [Command::Play(_)]),
            "{commands:?}"
        );
        assert!(app.incoming().is_none());
        assert!(app.starting_name().is_some());
    }

    #[test]
    fn the_saved_station_is_not_started_on_a_renderer_that_has_something_else_loaded() {
        let saved = |state, uri: &str| {
            let mut app = app_with_renderer();
            app.autostart = Some((station("Jazz").url, SavedState::Playing));
            let playing = Playing {
                state,
                uri: Some(uri.to_string()),
                ..Playing::default()
            };
            let commands = app.autostart(&station("Jazz").url, SavedState::Playing, &playing);
            (commands, app)
        };
        let optical = "http://127.0.0.1:8015/analoginput/analog/analog/0/opticalin1";
        for state in [
            TransportState::Playing,
            TransportState::Paused,
            TransportState::Stopped,
        ] {
            let (commands, app) = saved(state.clone(), optical);
            assert!(commands.is_empty(), "{state}");
            assert!(app.starting_name().is_none(), "{state}");
        }
        // what was left by this program, or by a station of the list, is ours
        let (commands, _) = saved(
            TransportState::Stopped,
            "http://192.168.0.121:49173/stream.wav",
        );
        assert_eq!(commands.len(), 1);
        let (commands, _) = saved(TransportState::Stopped, &station("Rock").url);
        assert_eq!(commands.len(), 1);
        // nothing loaded: free
        let (commands, _) = saved(TransportState::NoMediaPresent, optical);
        assert_eq!(commands.len(), 1);
    }

    #[test]
    fn quitting() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Char('q')));
        assert!(app.should_quit);
        let mut app = app_with_renderer();
        app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(app.should_quit);
    }

    #[test]
    fn a_finished_command_refreshes_the_status() {
        let mut app = app_with_renderer();
        assert_eq!(app.on_msg(Msg::Done(Done::Paused)), [Command::Refresh]);
        assert!(!app.notice.as_ref().unwrap().error);
        assert!(app.on_msg(failed("boom")).is_empty());
        assert!(app.notice.as_ref().unwrap().error);
    }

    fn paused_station(name: &str) -> SavedStation {
        SavedStation {
            state: SavedState::Paused,
            ..last_station(name)
        }
    }

    #[test]
    fn a_station_left_paused_is_shown_paused_and_not_started() {
        let mut app = App::new(vec![station("Jazz"), station("Rock")], None)
            .with_saved_station(Some(paused_station("Rock")), true);
        app.on_msg(Msg::Scanned(Ok(vec![renderer("WiiM", "u1")])));
        assert!(app.on_msg(status(TransportState::Stopped)).is_empty());
        assert_eq!(app.list.selected_station().unwrap().name, "Rock");
        let playing = app.playing.as_ref().unwrap();
        assert_eq!(playing.state, TransportState::Paused);
        assert_eq!(playing.station_url, Some(station("Rock").url));
        assert!(app.starting_name().is_none());
        // the next status does not undo it
        app.on_msg(status(TransportState::Stopped));
        assert_eq!(app.playing.as_ref().unwrap().state, TransportState::Paused);
        // nothing was started, so the file is left as it is
        assert_eq!(app.station_to_save(), None);
    }

    #[test]
    fn the_resume_key_starts_a_station_that_was_left_paused() {
        let mut app = App::new(vec![station("Jazz"), station("Rock")], None)
            .with_saved_station(Some(paused_station("Rock")), true);
        app.on_msg(Msg::Scanned(Ok(vec![renderer("WiiM", "u1")])));
        app.on_msg(status(TransportState::Stopped));
        assert_eq!(
            app.on_key(key(KeyCode::Char('p'))),
            [Command::Play(station("Rock"))]
        );
        assert!(!matches!(app.playback, Playback::Held(_)));
    }

    #[test]
    fn a_station_left_stopped_is_selected_and_not_started() {
        let saved = SavedStation {
            state: SavedState::Stopped,
            ..last_station("Rock")
        };
        let mut app = App::new(vec![station("Jazz"), station("Rock")], None)
            .with_saved_station(Some(saved), true);
        app.on_msg(Msg::Scanned(Ok(vec![renderer("WiiM", "u1")])));
        assert!(app.on_msg(status(TransportState::Stopped)).is_empty());
        assert_eq!(app.list.selected_station().unwrap().name, "Rock");
        assert!(!matches!(app.playback, Playback::Held(_)));
    }

    #[test]
    fn pausing_what_was_started_here_is_remembered() {
        let mut app = app_with_renderer();
        app.last_started = Some(station("Rock").url);
        assert_eq!(app.station_to_save().unwrap().state, SavedState::Playing);
        app.on_msg(Msg::Status {
            uuid: "u1".to_string(),
            result: Ok(Playing {
                state: TransportState::Paused,
                station_url: Some(station("Rock").url),
                ..Playing::default()
            }),
        });
        assert_eq!(app.station_to_save().unwrap().state, SavedState::Paused);
        assert_eq!(app.station_to_save(), None, "saved: nothing more to do");
        app.on_msg(Msg::Stopped);
        assert_eq!(app.station_to_save().unwrap().state, SavedState::Stopped);
    }

    #[test]
    fn a_notice_stays_for_reading_and_then_fades_away() {
        use std::time::Duration;
        let notice = Notice::new("Playing Fréquence 3 (Ogg FLAC is converted)", false);
        assert!((notice.strength_at(Duration::from_secs(2)) - 1.0).abs() < f32::EPSILON);
        assert_eq!(notice.strength_at(Duration::from_secs(60)), 0.0);
        let hold = hold_time(notice.text.chars().count(), false);
        let middle = notice.strength_at(hold + FADE / 2);
        assert!(middle > 0.4 && middle < 0.6, "{middle}");
        assert!(hold >= Duration::from_secs(4), "time to read it");
        // an error stays longer
        assert!(hold_time(40, true) > hold_time(40, false));
    }

    #[test]
    fn a_buffer_that_arrives_after_its_station_was_given_up_is_dropped() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Enter));
        app.on_msg(failed("boom"));
        assert!(matches!(app.playback, Playback::Idle));
        app.on_msg(Msg::Loading(a_live()));
        assert!(!is_loading_buffer(&app));
        app.sync_meters();
        assert!(
            app.buffer.is_none(),
            "no buffer of a station that is not loading"
        );
    }

    #[test]
    fn a_start_replaces_a_resume_and_only_one_of_them_is_going_on() {
        let mut app = playing_station("Jazz");
        app.playing.as_mut().unwrap().state = TransportState::Paused;
        app.on_key(key(KeyCode::Char('p')));
        assert!(app.is_resuming());
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        assert_eq!(app.starting_name(), Some("Rock"));
        assert!(!app.is_resuming(), "the new station is what loads now");
        // a command that is done does not end the start of a station
        app.on_msg(Msg::Done(Done::Paused));
        assert_eq!(app.starting_name(), Some("Rock"));
    }

    #[test]
    fn choosing_another_renderer_gives_up_what_was_being_started() {
        let mut app = App::new(vec![station("A")], None);
        app.on_msg(Msg::Scanned(Ok(vec![
            renderer("A", "u1"),
            renderer("B", "u2"),
        ])));
        app.on_key(key(KeyCode::Enter)); // renderer A
        app.on_key(key(KeyCode::Enter)); // station A
        assert!(app.starting_name().is_some());
        app.on_key(key(KeyCode::Char('d')));
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        assert_eq!(app.active, Some(1));
        assert!(matches!(app.playback, Playback::Idle));
    }

    #[test]
    fn the_screen_writes_the_words_for_what_a_command_did() {
        let said = |msg: Msg| {
            let mut app = app_with_renderer();
            app.on_msg(msg);
            let notice = app.notice.expect("something is said");
            (notice.text, notice.error)
        };
        let ok = |text: &str| (text.to_string(), false);
        let bad = |text: &str| (text.to_string(), true);
        assert_eq!(said(Msg::Done(Done::Paused)), ok("Paused"));
        assert_eq!(said(Msg::Done(Done::Resumed)), ok("Playing"));
        assert_eq!(said(Msg::Done(Done::Volume(42))), ok("Volume 42"));
        assert_eq!(said(Msg::Done(Done::Muted(true))), ok("Muted"));
        assert_eq!(said(Msg::Done(Done::Muted(false))), ok("Unmuted"));
        assert_eq!(
            said(Msg::Retrying {
                station: "Rock".to_string()
            }),
            ok("Rock did not start: trying again (the renderer may have been asleep)")
        );
        assert_eq!(
            said(Msg::Failed(Failure::NoVolumeControl)),
            bad("This renderer has no volume control")
        );
        for (action, words) in [
            (Action::Play, "Cannot start playback: no"),
            (Action::Pause, "Cannot pause: no"),
            (Action::Stop, "Cannot stop: no"),
            (Action::Volume, "Cannot change the volume: no"),
            (Action::Mute, "Cannot change mute: no"),
        ] {
            let failure = Failure::Failed {
                action,
                error: "no".to_string(),
            };
            assert_eq!(said(Msg::Failed(failure)), bad(words));
        }
        assert_eq!(
            said(Msg::SwitchFailed {
                station: "Rock".to_string(),
                failure: SwitchFailure::Station("timeout".to_string()),
            }),
            bad("Cannot start Rock: timeout. The station that was playing goes on")
        );
        assert_eq!(
            said(Msg::SwitchFailed {
                station: "Rock".to_string(),
                failure: SwitchFailure::Renderer("refused".to_string()),
            }),
            bad("Cannot start playback: refused")
        );
        assert_eq!(
            said(Msg::Status {
                uuid: "u1".to_string(),
                result: Err("timeout".to_string()),
            }),
            bad("Cannot read the state: timeout")
        );
    }

    #[test]
    fn a_station_that_started_is_told_by_its_name() {
        let mut app = tuning();
        app.on_msg(switched(std::time::Duration::ZERO));
        assert_eq!(app.notice.as_ref().unwrap().text, "Playing Rock");
        let mut app = tuning();
        app.on_msg(switched(std::time::Duration::from_secs(60)));
        assert_eq!(app.notice.as_ref().unwrap().text, "Playing Rock");
    }

    #[test]
    fn a_read_of_the_renderer_that_is_under_way_is_not_asked_for_again() {
        let mut app = app_with_renderer();
        assert_eq!(app.admit(vec![Command::Refresh]), [Command::Refresh]);
        assert!(app.admit(vec![Command::Refresh]).is_empty(), "under way");
        // other commands are not held back by it
        assert_eq!(app.admit(vec![Command::Stop]), [Command::Stop]);
        // the answer frees it
        app.on_msg(status(TransportState::Stopped));
        assert_eq!(app.admit(vec![Command::Refresh]), [Command::Refresh]);
    }

    #[test]
    fn a_station_that_went_over_by_itself_is_read_at_once_and_only_once() {
        let mut app = app_with_renderer();
        app.refresh_wanted = true;
        assert_eq!(app.admit(Vec::new()), [Command::Refresh]);
        assert!(app.admit(Vec::new()).is_empty());
    }

    #[test]
    fn only_what_the_user_does_takes_back_an_automatic_start() {
        let auto = Command::AutoPlay(station("Rock"));
        assert!(auto.is_automatic() && auto.replaces_automatic_start());
        assert!(Command::Switch(station("Rock")).is_automatic());
        for command in [
            Command::Play(station("Rock")),
            Command::Stop,
            Command::CancelSwitch,
        ] {
            assert!(command.replaces_automatic_start(), "{command:?}");
            assert!(!command.is_automatic(), "{command:?}");
        }
        for command in [
            Command::Pause,
            Command::Resume,
            Command::Refresh,
            Command::Scan,
        ] {
            assert!(!command.replaces_automatic_start(), "{command:?}");
        }
    }

    #[test]
    fn the_renderer_and_the_station_in_use_are_written_to_the_configuration_file() {
        let path = std::env::temp_dir().join(format!(
            "streamer-tui-save-{}-{:?}.toml",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_file(&path);
        let mut app = app_with_renderer().with_config_path(Some(path.clone()));
        app.last_started = Some(station("Rock").url);
        app.save_config();
        let config = streamer_core::config::Config::load(&path).unwrap();
        assert_eq!(config.renderer.unwrap().uuid, "u1");
        assert_eq!(config.station.unwrap().name, "Rock");
        assert!(app.notice.is_none());
        // nothing changed: nothing is written, and nothing is said
        std::fs::remove_file(&path).unwrap();
        app.save_config();
        assert!(!path.exists());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_configuration_file_that_cannot_be_written_is_an_error_on_the_status_line() {
        // a file is in the way of the folder
        let blocked = std::env::temp_dir().join(format!(
            "streamer-tui-blocked-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::write(&blocked, "").unwrap();
        let mut app = app_with_renderer().with_config_path(Some(blocked.join("config.toml")));
        app.save_config();
        let notice = app.notice.as_ref().expect("the user is told");
        assert!(
            notice.error && notice.text.contains("Could not save"),
            "{notice:?}"
        );
        let _ = std::fs::remove_file(&blocked);
    }

    #[test]
    fn a_notice_that_has_faded_is_taken_off() {
        let mut app = App::new(Vec::new(), None);
        app.info("Paused");
        app.tick_spinner();
        assert!(app.notice.is_some());
        app.notice.as_mut().unwrap().shown -= std::time::Duration::from_secs(60);
        app.tick_spinner();
        assert!(app.notice.is_none());
    }
}
