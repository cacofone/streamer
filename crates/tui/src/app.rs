//! The state of the terminal UI and what the keys do. No terminal and no network in here, so
//! all of it can be tested.

use crate::glyphs::Glyphs;
use streamer_core::config::{SavedRenderer, SavedState, SavedStation};
use streamer_core::playlist::Station;
use streamer_core::renderer::{Playback, Renderer};
use streamer_core::stream::{BufferStatus, RelayControl, TrackInfo};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::widgets::ListState;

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
    /// Start a station while another one plays: the new buffer fills first, and what plays goes
    /// on until it is ready.
    Switch(Station),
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

/// An answer to a [`Command`].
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
    /// The relay of the station that is starting exists, and its buffer is filling. Sent while
    /// the stream is still starting, so that the buffer can be shown from the first moment.
    Buffering(RelayControl),
    /// A station started playing. The playback must be kept while it plays: it holds the relay
    /// when the stream goes through this program.
    Playing {
        text: String,
        playback: Playback,
        /// The address of the station, in the playlist.
        station_url: String,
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
        detail: Option<String>,
        /// Whether the playlist was changed, or why it could not be written.
        saved: Result<bool, String>,
    },
    /// A check could not even start.
    CheckFailed(String),
    /// A command worked; the text says what happened.
    Done(String),
    /// Something to tell while a command is still running (a start that is tried again).
    Info(String),
    /// A start behind a station that plays failed: that one plays on.
    SwitchFailed(String),
    /// A command failed.
    Failed(String),
}

/// How long after the new station is shown a renderer's report of the old address is taken as
/// late, not as the truth.
const RETIRED_RELAY_GRACE: std::time::Duration = std::time::Duration::from_secs(10);

/// Which station of the playlist a renderer is playing, given the address it reports.
///
/// Usually that is the station's own address. A stream that is relayed through this computer is
/// reported under the relay's address, so `relay` (the relay's address and the address of the
/// station behind it) is looked at too.
pub fn resolve_station<'a>(
    reported: &str,
    relay: Option<&(String, String)>,
    stations: &'a [Station],
) -> Option<&'a Station> {
    if let Some(station) = stations.iter().find(|s| same_address(&s.url, reported)) {
        return Some(station);
    }
    let (relay_url, station_url) = relay?;
    // each start of the stream has its own query (`?start=2`): it is the same relay
    if same_address(without_query(relay_url), without_query(reported)) {
        return stations.iter().find(|s| &s.url == station_url);
    }
    // a renderer may write the path differently: the relay is the one at that host and port
    if authority(relay_url).is_some_and(|a| authority(reported) == Some(a)) {
        return stations.iter().find(|s| &s.url == station_url);
    }
    None
}

/// The host and port of an address.
fn authority(address: &str) -> Option<String> {
    let url = url::Url::parse(address).ok()?;
    Some(format!(
        "{}:{}",
        url.host_str()?,
        url.port_or_known_default()?
    ))
}

/// An address without its query.
pub fn without_query(address: &str) -> &str {
    address.split('?').next().unwrap_or(address)
}

/// Whether two addresses are the same, ignoring how they are written (a trailing slash on a
/// bare host, the case of the host).
fn same_address(a: &str, b: &str) -> bool {
    a == b
        || matches!(
            (url::Url::parse(a), url::Url::parse(b)),
            (Ok(a), Ok(b)) if a == b
        )
}

/// What the active renderer is doing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Playing {
    /// `PLAYING`, `STOPPED`, `PAUSED_PLAYBACK`, ...
    pub state: String,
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
    /// The control of its buffer, once it has one (a stream that goes straight to the renderer
    /// has none).
    pub control: Option<RelayControl>,
    /// How full its buffer is: read again for every draw.
    pub buffer: Option<BufferStatus>,
}

/// Everything the screen shows.
pub struct App {
    pub stations: Vec<Station>,
    /// Text typed after `/`; only stations whose name contains it are listed.
    pub filter: String,
    /// Whether typed characters go to the filter.
    pub filtering: bool,
    /// The selected row of the visible stations.
    pub selected: usize,
    /// The scroll position of the station list. It must live as long as the app: a list that
    /// starts from a fresh state on every draw jumps instead of scrolling.
    pub list: ListState,
    pub renderers: Vec<Renderer>,
    /// Index into `renderers` of the renderer being controlled.
    pub active: Option<usize>,
    /// Whether the renderer list is open.
    pub picking: bool,
    /// The selected row of the renderer list.
    pub pick: usize,
    pub scanning: bool,
    /// The name of the station that was just started and is not playing yet.
    pub starting: Option<String>,
    /// A paused station is being resumed and is not playing again yet.
    pub resuming: bool,
    /// Pauses and resumes the relay of the playing station, when the stream goes through one.
    pub relay_control: Option<RelayControl>,
    /// How full the buffer of the relay is, when there is one. Read again before every draw.
    pub buffer: Option<BufferStatus>,
    /// The song that is heard, from the relay, when the stream goes through one. Read again
    /// before every draw, because a song changes at a moment of its own.
    pub track: Option<TrackInfo>,
    /// Which frame of the spinner is shown; it advances while something is loading.
    pub spinner_frame: usize,
    /// A check of streams is running: (done, total).
    pub checking: Option<(usize, usize)>,
    pub playing: Option<Playing>,
    pub notice: Option<Notice>,
    pub should_quit: bool,
    /// The station that was started from here, kept for as long as it plays.
    pub playback: Option<Playback>,
    /// When the station is relayed: the relay's address, and the station's.
    pub relay: Option<(String, String)>,
    /// The station that is being loaded behind the one that plays: the one that plays is shown as
    /// it was until the new one is ready.
    pub incoming: Option<Incoming>,
    /// A station that went over by itself is shown from this moment on: until then the top block
    /// is the one of the station that is still heard.
    deferred: Option<(std::time::Instant, Box<Msg>)>,
    /// The relay of the station that was heard before a switch: a renderer goes on reporting its
    /// address for a few seconds after the new station has been shown.
    retired_relay: Option<(String, String)>,
    /// When the new station was shown, while the renderer has not yet reported it.
    swapped_at: Option<std::time::Instant>,
    /// When Enter was pressed on the station that is loading behind the one that plays.
    switch_started: Option<std::time::Instant>,
    /// Set when the screen should read the renderer's state again at once.
    pub refresh_wanted: bool,
    /// The symbols to draw.
    pub glyphs: Glyphs,
    /// A renderer the user asked for on the command line (name or uuid).
    device_hint: Option<String>,
    /// The renderer that the configuration file holds (the one that was used last).
    saved: Option<SavedRenderer>,
    /// The saved renderer that is being looked for at its saved address, before any search.
    pub connecting: Option<String>,
    /// The station that the configuration file holds (the one started last).
    saved_station: Option<SavedStation>,
    /// The address of the station to start when the renderer's state is first known, if it is
    /// not playing anything then: the one that was started last.
    autostart: Option<(String, SavedState)>,
    /// The address of the station that was started last from here.
    last_started: Option<String>,
    /// What that station was doing last, as far as this program knows.
    station_state: SavedState,
    /// The address of the station that was paused when the program was left last: it is shown
    /// as paused, and the resume key starts it, but nothing has been sent to the renderer.
    held: Option<String>,
}

impl App {
    /// A new app. `device_hint` picks the renderer without asking once it is found.
    pub fn new(stations: Vec<Station>, device_hint: Option<String>) -> App {
        App {
            stations,
            filter: String::new(),
            filtering: false,
            selected: 0,
            list: ListState::default(),
            renderers: Vec::new(),
            active: None,
            picking: false,
            pick: 0,
            scanning: true,
            starting: None,
            resuming: false,
            relay_control: None,
            buffer: None,
            track: None,
            spinner_frame: 0,
            checking: None,
            playing: None,
            notice: None,
            should_quit: false,
            playback: None,
            relay: None,
            incoming: None,
            deferred: None,
            retired_relay: None,
            swapped_at: None,
            switch_started: None,
            refresh_wanted: false,
            glyphs: Glyphs::UNICODE,
            device_hint,
            saved: None,
            connecting: None,
            saved_station: None,
            autostart: None,
            last_started: None,
            station_state: SavedState::Playing,
            held: None,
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
            self.connecting = Some(saved.name.clone());
        }
        self.saved = saved;
        self
    }

    /// What to do first: find the saved renderer, or else search.
    pub fn first_command(&self) -> Command {
        match (&self.connecting, &self.saved) {
            (Some(_), Some(saved)) => Command::Connect(saved.clone()),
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

    /// What the renderer already does with this station, if it plays it, starts it or resumes
    /// it: `playing`, `starting` or `resuming`. A station that is paused or stopped is none of
    /// these: asking for it starts it again.
    fn already(&self, station: &Station) -> Option<&'static str> {
        if self.starting.as_deref() == Some(station.name.as_str())
            || self
                .incoming
                .as_ref()
                .is_some_and(|i| i.name == station.name)
        {
            return Some("starting");
        }
        let loaded = self.playing.as_ref().and_then(|p| p.station_url.as_deref())
            == Some(station.url.as_str());
        match (loaded, self.resuming, self.is_playing()) {
            (true, true, _) => Some("resuming"),
            (true, false, true) => Some("playing"),
            _ => None,
        }
    }

    /// The station that was loading behind the one that played is the one that plays now: the top
    /// block shows it, with its buffer.
    fn apply_playing(
        &mut self,
        text: String,
        playback: Playback,
        station_url: String,
        trigger: &str,
    ) -> Vec<Command> {
        self.starting = None;
        self.incoming = None;
        self.deferred = None;
        self.resuming = false;
        self.last_started = Some(station_url.clone());
        self.relay_control = playback.control();
        // the old playback, and its relay, end here
        if self.relay.is_some() {
            self.retired_relay = self.relay.take();
            self.swapped_at = Some(std::time::Instant::now());
        }
        tracing::debug!(
            trigger,
            since_enter = ?self.switch_started.map(|t| t.elapsed()),
            "tui: the new station is shown"
        );
        self.switch_started = None;
        self.relay = playback
            .relay_url()
            .map(|relay| (relay.to_string(), station_url));
        self.playback = Some(playback);
        self.info(text);
        vec![Command::Refresh]
    }

    /// Forgets the retired relay once the renderer reports the new one, or when too much time
    /// has passed for the renderer's old report to be a delay.
    fn settle_retired(&mut self, playing: &Playing) {
        let Some(swapped) = self.swapped_at else {
            return;
        };
        let reports_new = playing.station_url.is_some()
            && self
                .relay
                .as_ref()
                .is_some_and(|(_, url)| playing.station_url.as_deref() == Some(url.as_str()))
            && playing.uri.as_deref().is_some_and(|uri| {
                self.retired_relay
                    .as_ref()
                    .is_none_or(|(old, _)| !same_address(without_query(old), without_query(uri)))
            });
        if reports_new || swapped.elapsed() > RETIRED_RELAY_GRACE {
            tracing::debug!(
                reports_new,
                since_swap = ?swapped.elapsed(),
                "tui: the renderer now reports the new station"
            );
            self.retired_relay = None;
            self.swapped_at = None;
        }
    }

    /// Shows the station that is heard now, when it was waiting for the old one to be played
    /// out. Returns whether it did.
    fn flush_deferred(&mut self, trigger: &str) -> bool {
        let Some((_, msg)) = self.deferred.take() else {
            return false;
        };
        if let Msg::Playing {
            text,
            playback,
            station_url,
        } = *msg
        {
            self.apply_playing(text, playback, station_url, trigger);
            self.refresh_wanted = true;
        }
        true
    }

    /// Notes that the station that was started here plays or is paused, as the renderer says,
    /// so that the file says what it was doing when the program is left.
    fn note_station_state(&mut self, playing: &Playing) {
        if self.starting.is_some() || self.resuming || self.last_started.is_none() {
            return;
        }
        if playing.station_url.as_deref() != self.last_started.as_deref() {
            return;
        }
        match playing.state.as_str() {
            "PLAYING" => self.station_state = SavedState::Playing,
            "PAUSED_PLAYBACK" => self.station_state = SavedState::Paused,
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
        if self.relay_control.is_some() {
            // through the relay: what the renderer reports is only what it was told
            return None;
        }
        self.playing
            .as_ref()
            .and_then(|p| p.track.as_ref())
            .filter(|t| !t.is_empty())
    }

    /// Whether the renderer is playing.
    pub fn is_playing(&self) -> bool {
        self.playing.as_ref().is_some_and(|p| p.state == "PLAYING")
    }

    /// What the `p` key does now, for the line of key hints: `pause` while playing, `resume`
    /// otherwise.
    pub fn pause_key_action(&self) -> &'static str {
        if self.is_playing() { "pause" } else { "resume" }
    }

    /// Whether something is loading: a station asked for, a paused one resumed, or a loading
    /// state reported by the renderer. The top block shows a spinner meanwhile.
    pub fn is_loading(&self) -> bool {
        self.starting.is_some()
            || self.resuming
            || self
                .playing
                .as_ref()
                .is_some_and(|p| p.state == "TRANSITIONING")
    }

    /// Moves the spinner on by one frame, while something is loading.
    pub fn tick_spinner(&mut self) {
        if self
            .deferred
            .as_ref()
            .is_some_and(|(at, _)| *at <= std::time::Instant::now())
        {
            self.flush_deferred("timer");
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
        self.notice = None;
        // what the keys act on is the station that plays now
        if matches!(
            key.code,
            KeyCode::Enter | KeyCode::Char('p') | KeyCode::Char('s')
        ) {
            self.flush_deferred("key");
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.should_quit = true;
            return Vec::new();
        }
        if self.picking {
            return self.on_picker_key(key);
        }
        if self.filtering {
            self.on_filter_key(key);
            return Vec::new();
        }
        match key.code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Up | KeyCode::Char('k') => self.move_selection(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_selection(1),
            KeyCode::PageUp => self.move_selection(-10),
            KeyCode::PageDown => self.move_selection(10),
            KeyCode::Home | KeyCode::Char('g') => {
                self.selected = 0;
                self.list = ListState::default();
            }
            KeyCode::End | KeyCode::Char('G') => {
                self.selected = self.visible().len().saturating_sub(1);
            }
            KeyCode::Char('/') => self.filtering = true,
            KeyCode::Esc => {
                self.filter.clear();
                self.reset_list();
            }
            KeyCode::Char('d') => self.open_picker(),
            KeyCode::Char('r') => {
                self.scanning = true;
                return vec![Command::Scan];
            }
            KeyCode::Char('c') => return self.check(false),
            KeyCode::Char('C') => return self.check(true),
            KeyCode::Enter => {
                return self.with_renderer(|app| {
                    // the station that is already playing (or starting, or being resumed) is not
                    // started again: the user is told on the status line, and nothing happens
                    if let Some(station) = app.selected_station()
                        && let Some(state) = app.already(station)
                    {
                        let text = format!("{} is already {state}", station.name);
                        app.info(text);
                        return Vec::new();
                    }
                    app.selected_station()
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
                if let Some(url) = self.held.clone()
                    && let Some(station) = self.stations.iter().find(|s| s.url == url).cloned()
                {
                    return self.with_renderer(|app| vec![app.start(station)]);
                }
                if self.starting.is_some() {
                    // nothing to pause or resume yet
                    return Vec::new();
                }
                if self.resuming {
                    // a second resume would start the stream again while it is starting again
                    self.info("Already resuming");
                    return Vec::new();
                }
                let command = if self.is_playing() {
                    Command::Pause
                } else {
                    Command::Resume
                };
                return self.with_renderer(|app| {
                    // a resume shows "Resuming" next to the spinner, with the details staying
                    app.resuming = command == Command::Resume;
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
            self.stations
                .iter()
                .cloned()
                .enumerate()
                .map(|(i, s)| (i + 1, s))
                .collect()
        } else {
            let visible = self.visible();
            match visible.get(self.selected) {
                Some(&i) => vec![(i + 1, self.stations[i].clone())],
                None => return Vec::new(),
            }
        };
        self.checking = Some((0, stations.len()));
        vec![Command::Check(stations)]
    }

    /// Runs `commands` only when a renderer is chosen; otherwise says what to do.
    /// Starts a station: from now on until it plays, the top block says it is loading.
    fn start(&mut self, station: Station) -> Command {
        // while something plays it goes on until the new station is ready
        if self.is_playing() && self.starting.is_none() && !self.resuming {
            self.held = None;
            self.station_state = SavedState::Playing;
            self.incoming = Some(Incoming {
                name: station.name.clone(),
                control: None,
                buffer: None,
            });
            self.switch_started = Some(std::time::Instant::now());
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
        self.starting = Some(station.name.clone());
        // a station that was loading behind the old one is given up: this one replaces both, and
        // its buffer is the main one
        self.incoming = None;
        self.held = None;
        self.station_state = SavedState::Playing;
        self.spinner_frame = 0;
        // the buffer of the old station is of no interest now; the new station has one only if
        // it needs one, and tells when it has
        self.relay_control = None;
        self.buffer = None;
        self.track = None;
    }

    /// Starts the station that was started last, now that the renderer's state is known: unless
    /// the renderer is playing (it is not interrupted), or the station is not in the playlist
    /// any more.
    fn autostart(&mut self, url: &str, state: SavedState, playing: &Playing) -> Vec<Command> {
        let busy = matches!(playing.state.as_str(), "PLAYING" | "TRANSITIONING");
        let Some(index) = self.stations.iter().position(|s| s.url == url) else {
            return Vec::new();
        };
        let station = self.stations[index].clone();
        if busy || self.starting.is_some() {
            self.info(format!(
                "Not starting {}: the renderer is playing something",
                station.name
            ));
            return Vec::new();
        }
        // the list shows it, and the filter must not hide it
        self.filter.clear();
        self.selected = index;
        match state {
            SavedState::Playing => {
                self.begin_loading(&station);
                vec![Command::AutoPlay(station)]
            }
            SavedState::Paused => {
                // the renderer is not touched: it would have to play the station to pause it
                self.held = Some(station.url.clone());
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
            if self.scanning {
                self.info("Still searching for renderers...");
            } else {
                self.error("No renderer selected: press d to choose one, or r to search again");
            }
            return Vec::new();
        }
        commands(self)
    }

    /// Back to the top of the list, for when the stations shown have changed.
    fn reset_list(&mut self) {
        self.selected = 0;
        self.list = ListState::default();
    }

    fn move_selection(&mut self, by: isize) {
        let last = self.visible().len().saturating_sub(1);
        self.selected = self.selected.saturating_add_signed(by).min(last);
    }

    fn open_picker(&mut self) {
        if self.renderers.is_empty() {
            if self.scanning {
                self.info("Still searching for renderers...");
            } else {
                self.error("No renderers found: press r to search again");
            }
            return;
        }
        self.pick = self.active.unwrap_or(0);
        self.picking = true;
    }

    fn on_picker_key(&mut self, key: KeyEvent) -> Vec<Command> {
        let last = self.renderers.len().saturating_sub(1);
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.pick = self.pick.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.pick = (self.pick + 1).min(last),
            KeyCode::Esc | KeyCode::Char('q' | 'd') => self.picking = false,
            KeyCode::Enter => {
                self.picking = false;
                if self.active != Some(self.pick) {
                    self.active = Some(self.pick);
                    self.playing = None;
                    self.starting = None;
                    self.resuming = false;
                    self.relay_control = None;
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
            KeyCode::Up => self.move_selection(-1),
            KeyCode::Down => self.move_selection(1),
            KeyCode::PageUp => self.move_selection(-10),
            KeyCode::PageDown => self.move_selection(10),
            KeyCode::Enter => self.filtering = false,
            KeyCode::Esc => {
                self.filtering = false;
                self.filter.clear();
                self.reset_list();
            }
            KeyCode::Backspace => {
                self.filter.pop();
                self.reset_list();
            }
            KeyCode::Char(c) => {
                self.filter.push(c);
                self.reset_list();
            }
            _ => {}
        }
    }

    /// Handles an answer and returns what to do next.
    pub fn on_msg(&mut self, msg: Msg) -> Vec<Command> {
        match msg {
            Msg::Scanned(Ok(renderers)) => {
                self.scanning = false;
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
                self.connecting = None;
                self.scanning = false;
                self.renderers = vec![*renderer];
                self.active = Some(0);
                return vec![Command::Refresh];
            }
            Msg::Connected(Err(error)) => {
                // not there (it is off, or has another address): search for it like for any
                let name = self.connecting.take().unwrap_or_default();
                tracing::debug!(%error, "the saved renderer was not found at its address");
                self.info(format!("{name} was not at its saved address: searching..."));
                return vec![Command::Scan];
            }
            Msg::Scanned(Err(error)) => {
                self.scanning = false;
                self.error(format!("Search failed: {error}"));
            }
            Msg::Status { uuid, result } => {
                // an answer from a renderer that is no longer active is dropped
                if self.active_renderer().is_some_and(|r| r.uuid == uuid) {
                    match result {
                        Ok(playing) if self.incoming.is_some() && self.playing.is_some() => {
                            // a station is loading behind the one that plays: the top block
                            // stays as it is, except for the volume, which can be changed
                            if let Some(shown) = self.playing.as_mut() {
                                shown.volume = playing.volume;
                                shown.muted = playing.muted;
                            }
                            // a renderer that has stopped is not hidden by the frozen block
                            if matches!(playing.state.as_str(), "STOPPED" | "NO_MEDIA_PRESENT") {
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
                            // the renderer still reports the address of the station it went
                            // over from, for some seconds after the new one is heard: the new
                            // station is what is heard, so that is what is shown
                            self.settle_retired(&playing);
                            if playing.station_url.is_none()
                                && let Some(station) =
                                    self.retired_relay.as_ref().and_then(|retired| {
                                        let uri = playing.uri.as_deref()?;
                                        resolve_station(uri, Some(retired), &self.stations)?;
                                        let (_, current) = self.relay.as_ref()?;
                                        self.stations.iter().find(|s| &s.url == current)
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
                            if let (Some(url), Some(playing)) = (&self.held, &mut self.playing) {
                                playing.state = "PAUSED_PLAYBACK".to_string();
                                playing.station_url = Some(url.clone());
                            }
                            return commands;
                        }
                        Err(error) => self.error(error),
                    }
                }
            }
            Msg::Buffering(control) => match &mut self.incoming {
                // the buffer of the station that is loading behind the one that plays
                Some(incoming) => incoming.control = Some(control),
                None => self.relay_control = Some(control),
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
                    if let Some(station) = self.stations.iter_mut().find(|s| &s.url == url) {
                        streamer_core::check::apply(station, attributes);
                    }
                }
                let counts = match (detail, failed) {
                    // one station: what was found, so that the answer is on the screen
                    (Some(detail), _) => detail,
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
                text,
                playback,
                station_url,
            } => {
                // a renderer that goes over by itself plays what it was sent first: until then
                // the top block shows the station that is heard
                // the moment is counted from when the old stream was ended, not from now
                let at = playback.audible_at();
                if let Some(at) = at.filter(|at| *at > std::time::Instant::now())
                    && self.incoming.is_some()
                {
                    self.info(text.clone());
                    self.deferred = Some((
                        at,
                        Box::new(Msg::Playing {
                            text,
                            playback,
                            station_url,
                        }),
                    ));
                    return Vec::new();
                }
                return self.apply_playing(text, playback, station_url, "immediate");
            }
            Msg::Stopped => {
                if let Some(url) = self.held.take() {
                    self.last_started = Some(url);
                }
                self.station_state = SavedState::Stopped;
                self.starting = None;
                self.incoming = None;
                self.resuming = false;
                self.relay_control = None;
                self.playback = None;
                self.relay = None;
                self.info("Stopped");
                return vec![Command::Refresh];
            }
            Msg::Info(text) => self.info(text),
            Msg::SwitchFailed(text) => {
                // the new station did not come: what played goes on, and its buffer stays
                self.incoming = None;
                self.error(text);
            }
            Msg::Done(text) => {
                self.resuming = false;
                self.info(text);
                return vec![Command::Refresh];
            }
            Msg::Failed(text) => {
                // a station that was starting and failed has no buffer any more
                if self.starting.take().is_some() {
                    self.relay_control = None;
                }
                self.resuming = false;
                self.error(text);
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
    use streamer_core::upnp::{Service, ServiceKind};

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
        assert!(!app.scanning);
    }

    #[test]
    fn several_renderers_open_the_picker() {
        let mut app = App::new(vec![station("A")], None);
        let next = app.on_msg(Msg::Scanned(Ok(vec![
            renderer("A", "u1"),
            renderer("B", "u2"),
        ])));
        assert!(next.is_empty());
        assert!(app.picking && app.active.is_none());
        app.on_key(key(KeyCode::Down));
        let next = app.on_key(key(KeyCode::Enter));
        assert_eq!(app.active, Some(1));
        assert!(!app.picking);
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

    fn status(state: &str) -> Msg {
        Msg::Status {
            uuid: "u1".to_string(),
            result: Ok(Playing {
                state: state.to_string(),
                ..Playing::default()
            }),
        }
    }

    #[test]
    fn the_station_that_was_started_last_starts_when_the_renderer_is_first_heard_from() {
        let mut app = app_that_starts("Rock");
        let commands = app.on_msg(status("STOPPED"));
        assert_eq!(commands, [Command::AutoPlay(station("Rock"))]);
        // the top block says it loads, and the list has it selected
        assert_eq!(app.starting.as_deref(), Some("Rock"));
        assert_eq!(app.selected, 1);
        // only once: the next state does not start it again
        assert!(app.on_msg(status("STOPPED")).is_empty());
    }

    #[test]
    fn a_note_about_a_start_that_is_tried_again_keeps_the_station_loading() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        assert_eq!(app.starting.as_deref(), Some("Rock"));
        let next = app.on_msg(Msg::Info("Rock did not start: trying again".to_string()));
        assert!(next.is_empty());
        assert_eq!(app.starting.as_deref(), Some("Rock"), "still loading");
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
            app.on_msg(status("STOPPED")),
            [Command::AutoPlay(station("Rock"))]
        );
        assert_eq!(
            app.starting.as_deref(),
            Some("Rock"),
            "it shows loading meanwhile"
        );
    }

    #[test]
    fn nothing_is_started_when_the_renderer_is_playing_something() {
        for state in ["PLAYING", "TRANSITIONING"] {
            let mut app = app_that_starts("Rock");
            assert!(app.on_msg(status(state)).is_empty(), "{state}");
            assert!(app.starting.is_none());
            let notice = app.notice.as_ref().unwrap();
            assert!(notice.text.contains("Not starting Rock"), "{}", notice.text);
        }
        // and not later either, when it stops: the chance was at the start
        let mut app = app_that_starts("Rock");
        app.on_msg(status("PLAYING"));
        assert!(app.on_msg(status("STOPPED")).is_empty());
    }

    #[test]
    fn a_station_that_is_not_in_the_playlist_any_more_is_not_started() {
        let mut app = App::new(vec![station("Jazz")], None)
            .with_saved_station(Some(last_station("Gone")), true);
        app.on_msg(Msg::Scanned(Ok(vec![renderer("WiiM", "u1")])));
        assert!(app.on_msg(status("STOPPED")).is_empty());
        assert!(app.starting.is_none());
    }

    #[test]
    fn without_autoplay_the_last_station_is_not_started() {
        let mut app = App::new(vec![station("Jazz"), station("Rock")], None)
            .with_saved_station(Some(last_station("Rock")), false);
        app.on_msg(Msg::Scanned(Ok(vec![renderer("WiiM", "u1")])));
        assert!(app.on_msg(status("STOPPED")).is_empty());
    }

    #[test]
    fn the_filter_does_not_hide_the_station_that_starts() {
        let mut app = App::new(vec![station("Jazz"), station("Rock")], None)
            .with_saved_station(Some(last_station("Rock")), true);
        app.filter = "jazz".to_string();
        app.on_msg(Msg::Scanned(Ok(vec![renderer("WiiM", "u1")])));
        app.on_msg(status("STOPPED"));
        assert_eq!(app.filter, "");
        assert_eq!(
            app.selected_station().map(|s| s.name.as_str()),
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
            app.on_msg(status("STOPPED")),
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
        assert_eq!(app.connecting.as_deref(), Some("Living Room"));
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
        assert_eq!(app.connecting, None);
        assert_eq!(app.first_command(), Command::Scan);
    }

    #[test]
    fn the_saved_renderer_that_is_found_is_used_without_a_search_or_a_question() {
        let mut app = App::new(vec![station("A")], None)
            .with_saved_renderer(Some(saved("Living Room", "u1")));
        let next = app.on_msg(Msg::Connected(Ok(Box::new(renderer("Living Room", "u1")))));
        assert_eq!(next, [Command::Refresh]);
        assert_eq!(app.active, Some(0));
        assert!(!app.picking && !app.scanning);
        assert_eq!(app.connecting, None);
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
        assert!(app.scanning, "still searching");
        assert_eq!(app.connecting, None);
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
        assert!(!app.picking);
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
        app.scanning = false;
        assert!(app.on_key(key(KeyCode::Enter)).is_empty());
        assert!(app.notice.as_ref().unwrap().error);
        assert!(app.on_key(key(KeyCode::Char('p'))).is_empty());
    }

    #[test]
    fn p_pauses_when_playing_and_resumes_otherwise() {
        let mut app = app_with_renderer();
        assert_eq!(app.on_key(key(KeyCode::Char('p'))), [Command::Resume]);
        app.resuming = false; // the resume is over
        app.playing = Some(Playing {
            state: "PLAYING".to_string(),
            ..Playing::default()
        });
        assert_eq!(app.on_key(key(KeyCode::Char('p'))), [Command::Pause]);
        // paused: p resumes
        app.playing = Some(Playing {
            state: "PAUSED_PLAYBACK".to_string(),
            ..Playing::default()
        });
        assert_eq!(app.on_key(key(KeyCode::Char('p'))), [Command::Resume]);
    }

    #[test]
    fn the_space_bar_does_nothing() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Down));
        let selected = app.selected;
        // not while stopped, not while playing, and it never starts the highlighted station
        for state in ["STOPPED", "PLAYING", "PAUSED_PLAYBACK"] {
            app.playing = Some(Playing {
                state: state.to_string(),
                ..Playing::default()
            });
            assert!(app.on_key(key(KeyCode::Char(' '))).is_empty(), "{state}");
        }
        assert_eq!(app.selected, selected);
        assert!(!app.is_loading());
        assert!(app.notice.is_none());
    }

    #[test]
    fn the_hint_for_p_follows_the_state() {
        let mut app = app_with_renderer();
        assert_eq!(app.pause_key_action(), "resume", "nothing plays yet");
        for (state, hint) in [
            ("PLAYING", "pause"),
            ("PAUSED_PLAYBACK", "resume"),
            ("STOPPED", "resume"),
            ("TRANSITIONING", "resume"),
        ] {
            app.playing = Some(Playing {
                state: state.to_string(),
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
        assert!(app.filtering);
        for c in "jazz".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }
        assert_eq!(app.visible(), [0, 2]);
        app.on_key(key(KeyCode::Enter));
        assert!(!app.filtering);
        app.on_key(key(KeyCode::Char('j')));
        assert_eq!(app.selected_station().unwrap().name, "Jazz Live");
        app.on_key(key(KeyCode::Esc));
        assert_eq!(app.visible().len(), 3);
    }

    #[test]
    fn the_arrow_keys_move_through_the_list_while_searching() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Char('/')));
        assert!(app.filtering);
        app.on_key(key(KeyCode::Down));
        assert_eq!(app.selected, 1);
        assert!(app.filtering, "still searching");
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Down));
        assert_eq!(app.selected, 2, "the end of the list holds");
        app.on_key(key(KeyCode::Up));
        assert_eq!(app.selected, 1);
        app.on_key(key(KeyCode::PageUp));
        assert_eq!(app.selected, 0, "the top of the list holds");
        assert_eq!(app.filter, "", "moving does not type anything");
    }

    #[test]
    fn the_arrow_keys_move_within_the_matches_of_the_search() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Char('/')));
        for c in "jazz".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }
        // two matches: Jazz and Jazz Live
        assert_eq!(app.selected_station().unwrap().name, "Jazz");
        app.on_key(key(KeyCode::Down));
        assert_eq!(app.selected_station().unwrap().name, "Jazz Live");
        app.on_key(key(KeyCode::Down));
        assert_eq!(
            app.selected_station().unwrap().name,
            "Jazz Live",
            "no more matches"
        );
        // the selected match is what Enter keeps and then plays
        app.on_key(key(KeyCode::Enter));
        assert!(!app.filtering);
        assert_eq!(app.selected_station().unwrap().name, "Jazz Live");
        let commands = app.on_key(key(KeyCode::Enter));
        assert_eq!(commands, [Command::Play(station("Jazz Live"))]);
    }

    #[test]
    fn typing_again_starts_from_the_top_of_the_new_matches() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Char('/')));
        app.on_key(key(KeyCode::Char('j')));
        app.on_key(key(KeyCode::Down));
        assert_eq!(app.selected, 1);
        app.on_key(key(KeyCode::Char('a')));
        assert_eq!(app.selected, 0);
    }

    #[test]
    fn typing_in_the_filter_does_not_trigger_commands() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Char('/')));
        assert!(app.on_key(key(KeyCode::Char('s'))).is_empty());
        assert!(!app.should_quit);
        assert_eq!(app.filter, "s");
    }

    #[test]
    fn the_selection_stays_in_range() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Up));
        assert_eq!(app.selected, 0);
        app.on_key(key(KeyCode::End));
        assert_eq!(app.selected, 2);
        app.on_key(key(KeyCode::PageDown));
        assert_eq!(app.selected, 2);
    }

    #[test]
    fn status_of_another_renderer_is_ignored() {
        let mut app = app_with_renderer();
        let playing = Playing {
            state: "PLAYING".to_string(),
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
        assert_eq!(app.stations[0].container.as_deref(), Some("Ogg FLAC"));
        assert_eq!(
            app.stations[0].description.as_deref(),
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
        assert_eq!(app.stations[0].status.as_deref(), Some("ok"));
        app.on_key(key(KeyCode::Char('c')));
        assert!(
            app.checking.is_some(),
            "a new check can start after a failure"
        );
    }

    #[test]
    fn the_status_line_gives_what_a_check_of_one_station_found() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Char('c')));
        app.on_msg(Msg::Checked {
            updates: vec![],
            ok: 1,
            failed: 0,
            detail: Some(
                "Jazz: 24-bit/96 kHz, Ogg FLAC, song information: yes (A – B)".to_string(),
            ),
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
    fn a_station_is_found_by_the_address_the_renderer_reports() {
        let stations = [station("Jazz"), station("Rock")];
        // the renderer reports the station's own address
        assert_eq!(
            resolve_station("http://example.org/Rock", None, &stations)
                .unwrap()
                .name,
            "Rock"
        );
        // nothing matches, and no relay is known
        assert!(resolve_station("http://example.org/other", None, &stations).is_none());
    }

    #[test]
    fn a_relayed_station_is_found_whatever_the_query_of_the_address_is() {
        let stations = [station("Jazz"), station("Rock")];
        let relay = (
            "http://192.168.0.121:44575/token.flac".to_string(),
            station("Rock").url,
        );
        // the speaker reports the address it was told to load, with the query of that start
        for reported in [
            "http://192.168.0.121:44575/token.flac",
            "http://192.168.0.121:44575/token.flac?start=1",
            "http://192.168.0.121:44575/token.flac?start=12",
        ] {
            let found = resolve_station(reported, Some(&relay), &stations);
            assert_eq!(found.unwrap().name, "Rock", "{reported}");
        }
        // a renderer may write the path differently: the relay is the one at that host and port
        let found = resolve_station(
            "http://192.168.0.121:44575/other.flac?start=1",
            Some(&relay),
            &stations,
        );
        assert_eq!(found.unwrap().name, "Rock");
        // another port is another server
        assert!(
            resolve_station(
                "http://192.168.0.121:44576/token.flac",
                Some(&relay),
                &stations
            )
            .is_none()
        );
    }

    #[test]
    fn addresses_written_differently_are_the_same() {
        let stations = [Station {
            name: "Bare".to_string(),
            url: "http://Example.ORG/".to_string(),
            ..Station::default()
        }];
        // a bare host with and without the slash, and the host in another case
        assert!(resolve_station("http://example.org", None, &stations).is_some());
        assert!(resolve_station("http://EXAMPLE.org/", None, &stations).is_some());
        // a different path is another stream
        assert!(resolve_station("http://example.org/x", None, &stations).is_none());
    }

    #[test]
    fn a_relayed_station_is_found_by_the_address_of_the_relay() {
        let stations = [station("Jazz"), station("Rock")];
        let relay = (
            "http://192.168.0.121:44575/token.flac".to_string(),
            station("Rock").url,
        );
        // the renderer reports the relay's address, which is not in the playlist
        let found = resolve_station(
            "http://192.168.0.121:44575/token.flac",
            Some(&relay),
            &stations,
        );
        assert_eq!(found.unwrap().name, "Rock");
        // another relay's address is not this one
        assert!(
            resolve_station("http://192.168.0.121:1/other.flac", Some(&relay), &stations).is_none()
        );
    }

    #[test]
    fn pressing_enter_starts_the_loading_state_until_the_station_plays() {
        let mut app = app_with_renderer();
        assert!(!app.is_loading());
        app.on_key(key(KeyCode::Down));
        let commands = app.on_key(key(KeyCode::Enter));
        assert_eq!(commands, [Command::Play(station("Rock"))]);
        assert_eq!(app.starting.as_deref(), Some("Rock"));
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
                    app.on_msg(Msg::Failed("boom".to_string()));
                }
                1 => {
                    app.on_msg(Msg::Stopped);
                }
                _ => {
                    app.on_key(key(KeyCode::Esc));
                    app.starting = None;
                }
            }
            assert!(!app.is_loading(), "case {end}");
        }
    }

    #[test]
    fn a_renderer_that_reports_loading_counts_as_loading() {
        let mut app = app_with_renderer();
        app.playing = Some(Playing {
            state: "TRANSITIONING".to_string(),
            ..Playing::default()
        });
        assert!(app.is_loading());
        app.playing = Some(Playing {
            state: "PLAYING".to_string(),
            ..Playing::default()
        });
        assert!(!app.is_loading());
    }

    #[test]
    fn enter_without_a_renderer_does_not_start_loading() {
        let mut app = App::new(vec![station("A")], None);
        app.scanning = false;
        app.on_key(key(KeyCode::Enter));
        assert!(!app.is_loading());
    }

    #[test]
    fn p_to_resume_shows_resuming_until_it_is_done() {
        let mut app = app_with_renderer();
        app.playing = Some(Playing {
            state: "PAUSED_PLAYBACK".to_string(),
            ..Playing::default()
        });
        assert_eq!(app.on_key(key(KeyCode::Char('p'))), [Command::Resume]);
        assert!(app.resuming);
        assert!(app.is_loading(), "so that the spinner turns");
        assert!(app.starting.is_none(), "this is not a new station");
        // the command is done: Resuming goes away
        app.on_msg(Msg::Done("Playing".to_string()));
        assert!(!app.resuming && !app.is_loading());
    }

    #[test]
    fn p_to_pause_is_not_a_loading_state() {
        let mut app = app_with_renderer();
        app.playing = Some(Playing {
            state: "PLAYING".to_string(),
            ..Playing::default()
        });
        assert_eq!(app.on_key(key(KeyCode::Char('p'))), [Command::Pause]);
        assert!(!app.resuming && !app.is_loading());
    }

    #[test]
    fn a_failed_resume_ends_the_resuming_state() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Char('p')));
        assert!(app.resuming);
        app.on_msg(Msg::Failed("no".to_string()));
        assert!(!app.resuming);
    }

    #[test]
    fn nothing_resumes_without_a_renderer() {
        let mut app = App::new(vec![station("A")], None);
        app.scanning = false;
        assert!(app.on_key(key(KeyCode::Char('p'))).is_empty());
        assert!(!app.resuming);
    }

    /// The control of a relay, for the tests of what the app does with it. The relay is returned
    /// too: it must stay alive.
    async fn a_relay_control() -> (streamer_core::stream::Relay, RelayControl) {
        let relay = streamer_core::stream::Relay::start_with(
            "http://127.0.0.1:1/live",
            streamer_core::stream::Conversion::OggFlacToFlac,
            "audio/flac",
            "127.0.0.1".parse().unwrap(),
            Some(streamer_core::stream::BufferConfig::from_prefill_seconds(1)),
        )
        .await
        .unwrap();
        let control = relay.control().unwrap();
        (relay, control)
    }

    #[tokio::test]
    async fn through_the_relay_what_the_renderer_reports_is_never_the_song() {
        let (_relay, control) = a_relay_control().await;
        let mut app = app_with_renderer();
        app.relay_control = Some(control);
        // the renderer says what it was told: the name of the station, as a title
        app.playing = Some(Playing {
            state: "PLAYING".to_string(),
            track: Some(TrackInfo {
                title: Some("Radio Calico".to_string()),
                album: Some("Radio Calico".to_string()),
                ..TrackInfo::default()
            }),
            ..Playing::default()
        });
        // the relay has no song (the station names none): nothing is shown
        app.track = None;
        assert!(app.current_track().is_none(), "the echo is not a song");
        app.track = Some(TrackInfo::default());
        assert!(app.current_track().is_none());
        // the relay has one: that is the song
        app.track = Some(TrackInfo {
            title: Some("Hold Me Now".to_string()),
            ..TrackInfo::default()
        });
        assert_eq!(
            app.current_track().unwrap().title.as_deref(),
            Some("Hold Me Now")
        );
    }

    #[tokio::test]
    async fn the_buffer_is_taken_as_soon_as_the_relay_exists() {
        let (_relay, control) = a_relay_control().await;
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Enter));
        assert!(app.starting.is_some() && app.relay_control.is_none());
        // the relay is announced while the station is still starting
        let next = app.on_msg(Msg::Buffering(control));
        assert!(next.is_empty());
        assert!(
            app.relay_control.is_some(),
            "so its buffer can be shown at once"
        );
        assert!(
            app.is_loading() && app.starting.is_some(),
            "and it is still starting"
        );
    }

    #[tokio::test]
    async fn starting_another_station_drops_the_buffer_of_the_old_one() {
        let (_relay, control) = a_relay_control().await;
        let mut app = app_with_renderer();
        app.relay_control = Some(control);
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        assert!(
            app.relay_control.is_none(),
            "a station sent directly would show no buffer"
        );
        assert!(app.buffer.is_none());
    }

    #[tokio::test]
    async fn a_station_that_fails_to_start_leaves_no_buffer() {
        let (_relay, control) = a_relay_control().await;
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Enter));
        app.on_msg(Msg::Buffering(control));
        app.on_msg(Msg::Failed("the renderer would not play".to_string()));
        assert!(app.starting.is_none());
        assert!(app.relay_control.is_none());
    }

    #[tokio::test]
    async fn another_failure_does_not_take_the_buffer_of_a_station_that_plays() {
        let (_relay, control) = a_relay_control().await;
        let mut app = app_with_renderer();
        app.relay_control = Some(control);
        // nothing is starting: a failed volume change, say
        app.on_msg(Msg::Failed("cannot set the volume".to_string()));
        assert!(app.relay_control.is_some());
    }

    #[test]
    fn p_does_nothing_while_a_station_is_starting() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Enter));
        assert!(app.starting.is_some());
        assert!(app.on_key(key(KeyCode::Char('p'))).is_empty());
        assert!(!app.resuming);
    }

    /// An app whose renderer plays the station with this name.
    fn playing_station(name: &str) -> App {
        let mut app = app_with_renderer();
        app.playing = Some(Playing {
            state: "PLAYING".to_string(),
            station_url: Some(station(name).url),
            ..Playing::default()
        });
        app
    }

    #[test]
    fn enter_on_the_station_that_is_playing_does_nothing_and_says_so_on_the_status_line() {
        let mut app = playing_station("Jazz");
        // the selected row is Jazz
        assert_eq!(app.selected_station().unwrap().name, "Jazz");
        let commands = app.on_key(key(KeyCode::Enter));
        assert!(commands.is_empty(), "nothing is sent to the renderer");
        assert!(
            app.starting.is_none() && !app.is_loading(),
            "and nothing starts loading"
        );
        let notice = app.notice.as_ref().expect("the user is told");
        assert_eq!(notice.text, "Jazz is already playing");
        assert!(!notice.error, "it is information, not a failure");
        // the buffer and the relay of the playing station are left alone
        assert_eq!(app.playing.as_ref().unwrap().state, "PLAYING");
    }

    #[test]
    fn enter_on_another_station_loads_it_behind_the_one_that_plays() {
        let mut app = playing_station("Jazz");
        app.on_key(key(KeyCode::Down));
        let commands = app.on_key(key(KeyCode::Enter));
        assert_eq!(commands, [Command::Switch(station("Rock"))]);
        // the top block goes on showing what plays: nothing is "starting"
        assert!(app.starting.is_none() && !app.is_loading());
        assert_eq!(app.incoming.as_ref().unwrap().name, "Rock");
        assert_eq!(app.playing.as_ref().unwrap().state, "PLAYING");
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
        assert!(
            app.on_msg(Msg::SwitchFailed("Cannot start Rock".to_string()))
                .is_empty()
        );
        assert!(app.incoming.is_none());
        assert!(app.notice.as_ref().unwrap().error);
        assert_eq!(app.playing.as_ref().unwrap().state, "PLAYING");
    }

    #[test]
    fn stopping_ends_a_station_that_is_loading_behind() {
        let mut app = playing_station("Jazz");
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        app.on_msg(Msg::Stopped);
        assert!(app.incoming.is_none());
    }

    #[test]
    fn enter_on_a_paused_or_stopped_station_starts_it_again() {
        for state in ["PAUSED_PLAYBACK", "STOPPED", "NO_MEDIA_PRESENT"] {
            let mut app = playing_station("Jazz");
            app.playing.as_mut().unwrap().state = state.to_string();
            let commands = app.on_key(key(KeyCode::Enter));
            assert_eq!(commands, [Command::Play(station("Jazz"))], "{state}");
        }
    }

    #[test]
    fn enter_on_the_station_that_is_starting_or_resuming_does_nothing_either() {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Enter));
        assert_eq!(app.starting.as_deref(), Some("Jazz"));
        // pressed again while it loads
        assert!(app.on_key(key(KeyCode::Enter)).is_empty());
        assert_eq!(
            app.notice.as_ref().unwrap().text,
            "Jazz is already starting"
        );

        let mut app = playing_station("Jazz");
        app.playing.as_mut().unwrap().state = "PAUSED_PLAYBACK".to_string();
        app.on_key(key(KeyCode::Char('p')));
        assert!(app.resuming);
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
            state: "PLAYING".to_string(),
            station_url: None,
            ..Playing::default()
        });
        assert_eq!(
            app.on_key(key(KeyCode::Enter)),
            [Command::Switch(station("Jazz"))]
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
        app.playing.as_mut().unwrap().state = "PAUSED_PLAYBACK".to_string();
        assert_eq!(app.on_key(key(KeyCode::Char('p'))), [Command::Resume]);
        assert!(app.resuming);
        assert!(app.on_key(key(KeyCode::Char('p'))).is_empty());
        assert!(app.on_key(key(KeyCode::Char('p'))).is_empty());
        assert!(app.resuming, "the first resume goes on");
        // told on the status line, as information
        // (the notice goes away with the next key, so look at it right after a press)
        app.on_key(key(KeyCode::Char('p')));
        assert_eq!(app.notice.as_ref().unwrap().text, "Already resuming");
        assert!(!app.notice.as_ref().unwrap().error);
        // when it is done, p works again
        app.on_msg(Msg::Done("Playing".to_string()));
        assert!(!app.resuming);
    }

    #[test]
    fn starting_a_station_clears_the_song_of_the_old_one() {
        let mut app = playing_station("Jazz");
        app.playing.as_mut().unwrap().state = "STOPPED".to_string();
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

    #[tokio::test]
    async fn a_start_that_replaces_a_loading_one_makes_its_own_buffer_the_main_one() {
        let (_relay, control) = a_relay_control().await;
        let mut app = playing_station("Jazz");
        app.on_key(key(KeyCode::Down));
        assert_eq!(
            app.on_key(key(KeyCode::Enter)),
            [Command::Switch(station("Rock"))]
        );
        // the renderer took the new address and has not started it (it is no longer playing):
        // another station is chosen
        app.playing.as_mut().unwrap().state = "TRANSITIONING".to_string();
        app.on_key(key(KeyCode::Down));
        let commands = app.on_key(key(KeyCode::Enter));
        assert_eq!(commands, [Command::Play(station("Jazz Live"))]);
        assert!(app.incoming.is_none(), "nothing loads behind any more");
        app.on_msg(Msg::Buffering(control));
        assert!(app.relay_control.is_some(), "its buffer is the main one");
    }

    fn status_of(state: &str, uri: &str, volume: u8) -> Msg {
        Msg::Status {
            uuid: "u1".to_string(),
            result: Ok(Playing {
                state: state.to_string(),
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
            "TRANSITIONING",
            "http://192.0.2.1:1/new.flac",
            40,
        ));
        let shown = app.playing.as_ref().unwrap();
        assert_eq!(shown.state, "PLAYING");
        assert_eq!(shown.quality.as_deref(), Some("16-bit/44.1 kHz"));
        assert!(
            shown.station_url.is_some(),
            "the station that plays is still marked"
        );
        assert_eq!(shown.volume, Some(40), "the volume is still read");
        // when the station that loaded is given up, the renderer is shown as it is again
        app.on_msg(Msg::SwitchFailed("no".to_string()));
        app.on_msg(status_of("STOPPED", "http://192.0.2.1:1/new.flac", 40));
        assert_eq!(app.playing.as_ref().unwrap().state, "STOPPED");
    }

    #[tokio::test]
    async fn a_station_that_goes_over_by_itself_is_shown_when_the_old_one_has_been_played_out() {
        use streamer_core::renderer::Playback;
        let mut app = playing_station("Jazz");
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        // nothing is waiting: it is shown at once
        let _ = Playback::direct();
        // one that waits for the old audio
        app.deferred = Some((
            std::time::Instant::now() + std::time::Duration::from_secs(60),
            Box::new(Msg::Playing {
                text: "Playing Rock".to_string(),
                playback: Playback::direct(),
                station_url: station("Rock").url,
            }),
        ));
        app.tick_spinner();
        assert!(app.incoming.is_some() && app.deferred.is_some(), "not yet");
        assert_eq!(app.playing.as_ref().unwrap().state, "PLAYING");
        // the time has come
        app.deferred.as_mut().unwrap().0 -= std::time::Duration::from_secs(120);
        app.tick_spinner();
        assert!(app.incoming.is_none() && app.deferred.is_none());
        assert_eq!(app.last_started, Some(station("Rock").url));
        assert!(
            app.refresh_wanted,
            "the renderer is read again with the new address"
        );
    }

    /// An app that has just shown Rock after Jazz: the renderer still says Jazz's relay.
    fn just_swapped() -> App {
        let mut app = playing_station("Jazz");
        let rock = station("Rock");
        app.stations.push(rock.clone());
        app.relay = Some(("http://h:2/new.flac".to_string(), rock.url.clone()));
        app.retired_relay = Some(("http://h:1/old.flac".to_string(), station("Jazz").url));
        app.swapped_at = Some(std::time::Instant::now());
        app
    }

    fn reported(uri: &str, station_url: Option<String>) -> Msg {
        Msg::Status {
            uuid: "u1".to_string(),
            result: Ok(Playing {
                state: "PLAYING".to_string(),
                uri: Some(uri.to_string()),
                station_url,
                ..Playing::default()
            }),
        }
    }

    #[test]
    fn the_new_station_is_shown_whole_while_the_renderer_still_reports_the_old_address() {
        let mut app = just_swapped();
        app.on_msg(reported("http://h:1/old.flac", None));
        let shown = app.playing.as_ref().unwrap();
        assert_eq!(shown.title.as_deref(), Some(station("Rock").name.as_str()));
        assert_eq!(
            shown.station_url.as_deref(),
            Some(station("Rock").url.as_str())
        );
        assert!(app.retired_relay.is_some(), "still waiting for the new one");
    }

    #[test]
    fn the_retired_relay_is_forgotten_when_the_renderer_reports_the_new_one() {
        for uri in ["http://h:2/new.flac", "http://h:2/new.flac?start=3"] {
            let mut app = just_swapped();
            app.on_msg(reported(uri, Some(station("Rock").url)));
            assert!(app.retired_relay.is_none(), "{uri}");
            assert!(app.swapped_at.is_none(), "{uri}");
            let shown = app.playing.as_ref().unwrap();
            assert_eq!(shown.title, None, "what the renderer sent is kept");
            assert_eq!(
                shown.station_url.as_deref(),
                Some(station("Rock").url.as_str())
            );
        }
    }

    #[test]
    fn a_renderer_that_still_reports_the_old_address_after_ten_seconds_is_shown_as_it_is() {
        let mut app = just_swapped();
        app.swapped_at = Some(std::time::Instant::now() - std::time::Duration::from_secs(11));
        app.on_msg(reported("http://h:1/old.flac", None));
        assert!(app.retired_relay.is_none());
        let shown = app.playing.as_ref().unwrap();
        assert_eq!(shown.station_url, None);
        assert_eq!(shown.title, None);
    }

    #[test]
    fn the_deadline_is_counted_from_the_end_of_the_old_stream() {
        use streamer_core::renderer::Playback;
        let mut app = playing_station("Jazz");
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        let ended = std::time::Instant::now() + std::time::Duration::from_secs(30);
        app.on_msg(Msg::Playing {
            text: "Playing Rock".to_string(),
            playback: Playback::direct().heard_from(ended),
            station_url: station("Rock").url,
        });
        assert_eq!(app.deferred.as_ref().unwrap().0, ended);
        assert!(app.incoming.is_some());
        // a deadline that has already passed (slow renderer): shown at once
        let mut app = playing_station("Jazz");
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        let past = std::time::Instant::now() - std::time::Duration::from_secs(1);
        app.on_msg(Msg::Playing {
            text: "Playing Rock".to_string(),
            playback: Playback::direct().heard_from(past),
            station_url: station("Rock").url,
        });
        assert!(app.deferred.is_none() && app.incoming.is_none());
        assert_eq!(app.last_started, Some(station("Rock").url));
    }

    #[test]
    fn a_renderer_that_stops_while_a_station_loads_behind_is_an_error() {
        for state in ["STOPPED", "NO_MEDIA_PRESENT"] {
            let mut app = playing_station("Jazz");
            app.on_key(key(KeyCode::Down));
            app.on_key(key(KeyCode::Enter));
            app.on_msg(status_of(state, "http://192.0.2.1:1/x.flac", 40));
            assert!(app.notice.as_ref().unwrap().error, "{state}");
            assert!(app.incoming.is_some(), "the switch goes on");
            assert_eq!(app.playing.as_ref().unwrap().state, "PLAYING");
            app.on_msg(Msg::SwitchFailed("no".to_string()));
            assert!(app.incoming.is_none());
        }
    }

    #[test]
    fn enter_p_and_s_show_the_new_station_during_the_deferred_stretch() {
        use streamer_core::renderer::Playback;
        for code in [KeyCode::Enter, KeyCode::Char('p'), KeyCode::Char('s')] {
            let mut app = playing_station("Jazz");
            app.on_key(key(KeyCode::Down));
            app.on_key(key(KeyCode::Enter));
            app.on_msg(Msg::Playing {
                text: "Playing Rock".to_string(),
                playback: Playback::direct()
                    .heard_from(std::time::Instant::now() + std::time::Duration::from_secs(60)),
                station_url: station("Rock").url,
            });
            assert!(app.deferred.is_some());
            app.on_key(key(code));
            assert!(app.deferred.is_none(), "{code:?}");
            assert_eq!(app.last_started, Some(station("Rock").url));
        }
    }

    #[tokio::test]
    async fn the_buffer_that_arrives_while_loading_behind_is_the_new_ones() {
        let (_relay, control) = a_relay_control().await;
        let mut app = playing_station("Jazz");
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        app.on_msg(Msg::Buffering(control));
        assert!(app.incoming.as_ref().unwrap().control.is_some());
        assert!(
            app.relay_control.is_none(),
            "the playing one is not replaced"
        );
    }

    #[test]
    fn the_song_comes_from_the_relay_or_else_from_what_the_renderer_reports() {
        let mut app = app_with_renderer();
        assert!(app.current_track().is_none());
        app.playing = Some(Playing {
            state: "PLAYING".to_string(),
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
        assert_eq!(
            app.on_msg(Msg::Done("Paused".to_string())),
            [Command::Refresh]
        );
        assert!(!app.notice.as_ref().unwrap().error);
        assert!(app.on_msg(Msg::Failed("boom".to_string())).is_empty());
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
        assert!(app.on_msg(status("STOPPED")).is_empty());
        assert_eq!(app.selected_station().unwrap().name, "Rock");
        let playing = app.playing.as_ref().unwrap();
        assert_eq!(playing.state, "PAUSED_PLAYBACK");
        assert_eq!(playing.station_url, Some(station("Rock").url));
        assert!(app.starting.is_none());
        // the next status does not undo it
        app.on_msg(status("STOPPED"));
        assert_eq!(app.playing.as_ref().unwrap().state, "PAUSED_PLAYBACK");
        // nothing was started, so the file is left as it is
        assert_eq!(app.station_to_save(), None);
    }

    #[test]
    fn the_resume_key_starts_a_station_that_was_left_paused() {
        let mut app = App::new(vec![station("Jazz"), station("Rock")], None)
            .with_saved_station(Some(paused_station("Rock")), true);
        app.on_msg(Msg::Scanned(Ok(vec![renderer("WiiM", "u1")])));
        app.on_msg(status("STOPPED"));
        assert_eq!(
            app.on_key(key(KeyCode::Char('p'))),
            [Command::Play(station("Rock"))]
        );
        assert!(app.held.is_none());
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
        assert!(app.on_msg(status("STOPPED")).is_empty());
        assert_eq!(app.selected_station().unwrap().name, "Rock");
        assert!(app.held.is_none());
    }

    #[test]
    fn pausing_what_was_started_here_is_remembered() {
        let mut app = app_with_renderer();
        app.last_started = Some(station("Rock").url);
        assert_eq!(app.station_to_save().unwrap().state, SavedState::Playing);
        app.on_msg(Msg::Status {
            uuid: "u1".to_string(),
            result: Ok(Playing {
                state: "PAUSED_PLAYBACK".to_string(),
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
