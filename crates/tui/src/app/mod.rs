//! The state of the terminal UI and what the keys do. No terminal and no network in here, so
//! all of it can be tested.
//!
//! The state is [`App`], here. What the keys do is in [`keys`] (one table of keys drives the
//! handling and the help), what the answers of the commands do in [`messages`], the starting and
//! switching of stations in [`playback`], and the message under the lists in [`notice`].

mod keys;
mod messages;
mod notice;
mod playback;
#[cfg(test)]
mod tests;

use crate::glyphs::Glyphs;
use std::sync::Arc;
use streamer_core::config::{SavedRenderer, SavedState, SavedStation};
use streamer_core::playlist::Station;
use streamer_core::renderer::Renderer;
use streamer_core::session::PcmSession;
use streamer_core::stream::TrackInfo;
use streamer_core::stream::live::LiveStatus;

use ratatui::widgets::ListState;

pub use keys::{footer_rows, help_groups, key_hints};
#[cfg(test)]
pub use messages::describe_check;
pub use messages::{Action, Done, Failure, Msg, Playing, SwitchFailure};
pub use notice::Notice;
pub use playback::{Handover, Incoming, Playback};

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

    /// The renderer being controlled.
    pub fn active_renderer(&self) -> Option<&Renderer> {
        self.active.and_then(|i| self.renderers.get(i))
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

    /// The renderer to use without asking: the one named on the command line, or the only one.
    fn choose_renderer(&self) -> Option<usize> {
        if let Some(hint) = &self.device_hint {
            return self.renderers.iter().position(|r| r.matches(hint));
        }
        (self.renderers.len() == 1).then_some(0)
    }
}
