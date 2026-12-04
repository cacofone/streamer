//! The state of the terminal UI and what the keys do. No terminal and no network in here, so
//! all of it can be tested.

use crate::glyphs::Glyphs;
use streamer_core::playlist::Station;
use streamer_core::renderer::{Playback, Renderer};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// How much one press of `+` or `-` changes the volume.
pub const VOLUME_STEP: i16 = 5;

/// Something to do on the network. The event loop runs it and answers with a [`Msg`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Search for renderers.
    Scan,
    /// Load a station and play it.
    Play(Station),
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
}

/// An answer to a [`Command`].
#[derive(Debug)]
pub enum Msg {
    /// The renderers found.
    Scanned(Result<Vec<Renderer>, String>),
    /// The state of the renderer with this uuid.
    Status {
        uuid: String,
        result: Result<Playing, String>,
    },
    /// A station started playing. The playback must be kept while it plays: it holds the relay
    /// when the stream goes through this program.
    Playing { text: String, playback: Playback },
    /// Playback was stopped.
    Stopped,
    /// A command worked; the text says what happened.
    Done(String),
    /// A command failed.
    Failed(String),
}

/// What the active renderer is doing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Playing {
    /// `PLAYING`, `STOPPED`, `PAUSED_PLAYBACK`, ...
    pub state: String,
    /// The name of the station, or the title the renderer reports.
    pub title: Option<String>,
    /// The stream URL.
    pub uri: Option<String>,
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
    pub renderers: Vec<Renderer>,
    /// Index into `renderers` of the renderer being controlled.
    pub active: Option<usize>,
    /// Whether the renderer list is open.
    pub picking: bool,
    /// The selected row of the renderer list.
    pub pick: usize,
    pub scanning: bool,
    pub playing: Option<Playing>,
    pub notice: Option<Notice>,
    pub should_quit: bool,
    /// The station that was started from here, kept for as long as it plays.
    pub playback: Option<Playback>,
    /// The symbols to draw.
    pub glyphs: Glyphs,
    /// A renderer the user asked for on the command line (name or uuid).
    device_hint: Option<String>,
}

impl App {
    /// A new app. `device_hint` picks the renderer without asking once it is found.
    pub fn new(stations: Vec<Station>, device_hint: Option<String>) -> App {
        App {
            stations,
            filter: String::new(),
            filtering: false,
            selected: 0,
            renderers: Vec::new(),
            active: None,
            picking: false,
            pick: 0,
            scanning: true,
            playing: None,
            notice: None,
            should_quit: false,
            playback: None,
            glyphs: Glyphs::UNICODE,
            device_hint,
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

    /// The renderer being controlled.
    pub fn active_renderer(&self) -> Option<&Renderer> {
        self.active.and_then(|i| self.renderers.get(i))
    }

    fn info(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice {
            text: text.into(),
            error: false,
        });
    }

    fn error(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice {
            text: text.into(),
            error: true,
        });
    }

    /// Handles a key and returns what to do on the network.
    pub fn on_key(&mut self, key: KeyEvent) -> Vec<Command> {
        self.notice = None;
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
            KeyCode::Home | KeyCode::Char('g') => self.selected = 0,
            KeyCode::End | KeyCode::Char('G') => {
                self.selected = self.visible().len().saturating_sub(1);
            }
            KeyCode::Char('/') => self.filtering = true,
            KeyCode::Esc => {
                self.filter.clear();
                self.selected = 0;
            }
            KeyCode::Char('d') => self.open_picker(),
            KeyCode::Char('r') => {
                self.scanning = true;
                return vec![Command::Scan];
            }
            KeyCode::Enter => {
                return self.with_renderer(|app| {
                    app.selected_station()
                        .cloned()
                        .map(Command::Play)
                        .into_iter()
                        .collect()
                });
            }
            KeyCode::Char(' ') | KeyCode::Char('p') => {
                let playing = self.playing.as_ref().is_some_and(|p| p.state == "PLAYING");
                let command = if playing {
                    Command::Pause
                } else {
                    Command::Resume
                };
                return self.with_renderer(|_| vec![command]);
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

    /// Runs `commands` only when a renderer is chosen; otherwise says what to do.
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
                }
                return vec![Command::Refresh];
            }
            _ => {}
        }
        Vec::new()
    }

    fn on_filter_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Enter => self.filtering = false,
            KeyCode::Esc => {
                self.filtering = false;
                self.filter.clear();
                self.selected = 0;
            }
            KeyCode::Backspace => {
                self.filter.pop();
                self.selected = 0;
            }
            KeyCode::Char(c) => {
                self.filter.push(c);
                self.selected = 0;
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
            Msg::Scanned(Err(error)) => {
                self.scanning = false;
                self.error(format!("Search failed: {error}"));
            }
            Msg::Status { uuid, result } => {
                // an answer from a renderer that is no longer active is dropped
                if self.active_renderer().is_some_and(|r| r.uuid == uuid) {
                    match result {
                        Ok(playing) => self.playing = Some(playing),
                        Err(error) => self.error(error),
                    }
                }
            }
            Msg::Playing { text, playback } => {
                // the old playback, and its relay, end here
                self.playback = Some(playback);
                self.info(text);
                return vec![Command::Refresh];
            }
            Msg::Stopped => {
                self.playback = None;
                self.info("Stopped");
                return vec![Command::Refresh];
            }
            Msg::Done(text) => {
                self.info(text);
                return vec![Command::Refresh];
            }
            Msg::Failed(text) => self.error(text),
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
        assert!(app.on_key(key(KeyCode::Char(' '))).is_empty());
    }

    #[test]
    fn space_pauses_when_playing_and_resumes_otherwise() {
        let mut app = app_with_renderer();
        assert_eq!(app.on_key(key(KeyCode::Char(' '))), [Command::Resume]);
        app.playing = Some(Playing {
            state: "PLAYING".to_string(),
            ..Playing::default()
        });
        assert_eq!(app.on_key(key(KeyCode::Char(' '))), [Command::Pause]);
    }

    #[test]
    fn volume_mute_and_stop_keys() {
        let mut app = app_with_renderer();
        assert_eq!(app.on_key(key(KeyCode::Char('+'))), [Command::Volume(5)]);
        assert_eq!(app.on_key(key(KeyCode::Char('-'))), [Command::Volume(-5)]);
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
}
