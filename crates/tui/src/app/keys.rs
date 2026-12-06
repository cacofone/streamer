//! The keys. One table says what every key does in the list of stations, and the same table fills
//! the line of hints under the lists and the help box, so that they cannot disagree.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use streamer_core::playlist::Station;

use super::playback::{Already, Playback, Switch};
use super::{App, Command, Overlay, Search, VOLUME_STEP};

/// What a key does in the list of stations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intent {
    Quit,
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
    Filter,
    Help,
    /// Gives up the station that loads behind the one that plays, or else clears the filter.
    Escape,
    Devices,
    SearchAgain,
    Check,
    CheckAll,
    Play,
    PauseResume,
    Stop,
    VolumeUp,
    VolumeDown,
    Mute,
}

/// The headings of the help box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Playback,
    Stations,
    Renderer,
}

impl Group {
    const ALL: [Group; 3] = [Group::Playback, Group::Stations, Group::Renderer];

    fn heading(self) -> &'static str {
        match self {
            Group::Playback => "Playback",
            Group::Stations => "Stations",
            Group::Renderer => "Renderer",
        }
    }
}

/// How a key is written in the help.
pub(super) enum Label {
    Text(&'static str),
    /// The arrow keys, which are drawn differently in plain ASCII.
    Arrows,
}

/// What the line of hints says about a key.
pub(super) enum Hint {
    Text(&'static str),
    /// `Pause` while playing, `Resume` otherwise.
    PauseOrResume,
}

/// One row of the help: the keys that do it, and what it is called.
pub(super) struct Binding {
    label: Label,
    /// What it does, in the help box.
    help: &'static str,
    /// The heading of the help box that lists it; none for a key that the box does not list.
    group: Option<Group>,
    /// What the line of hints says; none for a key that it does not list.
    hint: Option<Hint>,
    pub(super) keys: &'static [(KeyCode, Intent)],
}

/// Every key of the list of stations. The order is the order of the help box and of the line of
/// hints.
pub(super) const BINDINGS: &[Binding] = &[
    Binding {
        label: Label::Text("Enter"),
        help: "Play",
        group: Some(Group::Playback),
        hint: Some(Hint::Text("Play")),
        keys: &[(KeyCode::Enter, Intent::Play)],
    },
    Binding {
        label: Label::Text("p"),
        help: "Pause / Resume",
        group: Some(Group::Playback),
        hint: Some(Hint::PauseOrResume),
        keys: &[(KeyCode::Char('p'), Intent::PauseResume)],
    },
    Binding {
        label: Label::Text("s"),
        help: "Stop",
        group: Some(Group::Playback),
        hint: Some(Hint::Text("Stop")),
        keys: &[(KeyCode::Char('s'), Intent::Stop)],
    },
    Binding {
        label: Label::Text("+/-"),
        help: "Volume",
        group: Some(Group::Playback),
        hint: Some(Hint::Text("Volume")),
        keys: &[
            (KeyCode::Char('+'), Intent::VolumeUp),
            (KeyCode::Char('='), Intent::VolumeUp),
            (KeyCode::Char('-'), Intent::VolumeDown),
            (KeyCode::Char('_'), Intent::VolumeDown),
        ],
    },
    Binding {
        label: Label::Text("m"),
        help: "Mute",
        group: Some(Group::Playback),
        hint: None,
        keys: &[(KeyCode::Char('m'), Intent::Mute)],
    },
    Binding {
        label: Label::Arrows,
        help: "Move",
        group: Some(Group::Stations),
        hint: None,
        keys: &[
            (KeyCode::Up, Intent::Up),
            (KeyCode::Char('k'), Intent::Up),
            (KeyCode::Down, Intent::Down),
            (KeyCode::Char('j'), Intent::Down),
            (KeyCode::PageUp, Intent::PageUp),
            (KeyCode::PageDown, Intent::PageDown),
        ],
    },
    Binding {
        label: Label::Text("g/G"),
        help: "First / last",
        group: Some(Group::Stations),
        hint: None,
        keys: &[
            (KeyCode::Char('g'), Intent::First),
            (KeyCode::Char('G'), Intent::Last),
        ],
    },
    Binding {
        label: Label::Text("Home/End"),
        help: "First / last",
        group: Some(Group::Stations),
        hint: None,
        keys: &[(KeyCode::Home, Intent::First), (KeyCode::End, Intent::Last)],
    },
    Binding {
        label: Label::Text("/"),
        help: "Filter",
        group: Some(Group::Stations),
        hint: None,
        keys: &[(KeyCode::Char('/'), Intent::Filter)],
    },
    Binding {
        label: Label::Text("c"),
        help: "Check station",
        group: Some(Group::Stations),
        hint: None,
        keys: &[(KeyCode::Char('c'), Intent::Check)],
    },
    Binding {
        label: Label::Text("C"),
        help: "Check all",
        group: Some(Group::Stations),
        hint: None,
        keys: &[(KeyCode::Char('C'), Intent::CheckAll)],
    },
    Binding {
        label: Label::Text("d"),
        help: "Choose device",
        group: Some(Group::Renderer),
        hint: None,
        keys: &[(KeyCode::Char('d'), Intent::Devices)],
    },
    Binding {
        label: Label::Text("r"),
        help: "Search again",
        group: Some(Group::Renderer),
        hint: None,
        keys: &[(KeyCode::Char('r'), Intent::SearchAgain)],
    },
    Binding {
        label: Label::Text("h"),
        help: "Help",
        group: None,
        hint: Some(Hint::Text("Help")),
        keys: &[
            (KeyCode::Char('h'), Intent::Help),
            (KeyCode::Char('?'), Intent::Help),
        ],
    },
    Binding {
        label: Label::Text("q"),
        help: "Quit",
        group: None,
        hint: Some(Hint::Text("Quit")),
        keys: &[(KeyCode::Char('q'), Intent::Quit)],
    },
    Binding {
        label: Label::Text("Esc"),
        help: "Cancel / clear the filter",
        group: None,
        hint: None,
        keys: &[(KeyCode::Esc, Intent::Escape)],
    },
];

/// The row that ends the help box, which says how to close it.
const HELP_CLOSE_ROW: (&str, &str) = ("h ? Esc", "Close this help");

/// What the key `code` does in the list of stations, if it does anything.
fn intent_for(code: KeyCode) -> Option<Intent> {
    BINDINGS
        .iter()
        .flat_map(|binding| binding.keys)
        .find_map(|(key, intent)| (*key == code).then_some(*intent))
}

/// What the help box lists, by heading: the keys and what they do.
pub fn help_groups(arrows: &'static str) -> Vec<(&'static str, Vec<(&'static str, &'static str)>)> {
    Group::ALL
        .into_iter()
        .map(|group| {
            let rows = BINDINGS
                .iter()
                .filter(|binding| binding.group == Some(group))
                .map(|binding| {
                    let label = match binding.label {
                        Label::Text(text) => text,
                        Label::Arrows => arrows,
                    };
                    (label, binding.help)
                })
                .collect();
            (group.heading(), rows)
        })
        .collect()
}

/// The rows that end the help box: how to quit, and how to close it.
pub fn footer_rows() -> [(&'static str, &'static str); 2] {
    let quit = BINDINGS
        .iter()
        .find(|binding| binding.keys.iter().any(|(_, i)| *i == Intent::Quit))
        .map(|binding| match binding.label {
            Label::Text(text) => (text, binding.help),
            Label::Arrows => ("", binding.help),
        })
        .unwrap_or(("q", "Quit"));
    [quit, HELP_CLOSE_ROW]
}

/// The keys of the renderer list.
const PICKER_HINTS: [(&str, &str); 3] =
    [("Up/Down", "Choose"), ("Enter", "Select"), ("Esc", "Close")];

/// The keys while the filter is typed.
const FILTER_HINTS: [(&str, &str); 4] = [
    ("Type", "Filter"),
    ("Up/Down", "Move"),
    ("Enter", "Keep"),
    ("Esc", "Clear"),
];

/// The line of hints under the lists: the key and what it does now.
pub fn key_hints(app: &App) -> Vec<(&'static str, String)> {
    match app.overlay {
        Overlay::Picker(_) => PICKER_HINTS
            .iter()
            .map(|(key, text)| (*key, text.to_string()))
            .collect(),
        Overlay::Filter => FILTER_HINTS
            .iter()
            .map(|(key, text)| (*key, text.to_string()))
            .collect(),
        Overlay::None | Overlay::Help => {
            let mut hints = Vec::new();
            // while a station loads behind the one that plays, Esc gives it up
            if app.is_tuning() {
                hints.push(("Esc", "Cancel".to_string()));
            }
            for binding in BINDINGS {
                let (Some(hint), Label::Text(key)) = (&binding.hint, &binding.label) else {
                    continue;
                };
                let text = match hint {
                    Hint::Text(text) => text.to_string(),
                    // `p` says what it does now: pause while playing, resume when paused
                    Hint::PauseOrResume => capitalized(app.pause_key_action()),
                };
                hints.push((*key, text));
            }
            hints
        }
    }
}

fn capitalized(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
        .unwrap_or_default()
}

/// Whether this is Ctrl-C.
fn is_ctrl_c(key: KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c')
}

impl App {
    /// Handles a key and returns what to do on the network.
    pub fn on_key(&mut self, key: KeyEvent) -> Vec<Command> {
        // the help box takes every key: it closes, or quits, and nothing else happens behind it
        if self.overlay == Overlay::Help {
            self.on_help_key(key);
            return Vec::new();
        }
        self.notice = None;
        // what pause and stop act on is the stream, whichever station is in it: nothing waits
        // for the keys
        if is_ctrl_c(key) {
            self.should_quit = true;
            return Vec::new();
        }
        match self.overlay {
            Overlay::Picker(row) => self.on_picker_key(key, row),
            Overlay::Filter => {
                self.on_filter_key(key);
                Vec::new()
            }
            Overlay::None | Overlay::Help => match intent_for(key.code) {
                Some(intent) => self.on_intent(intent),
                None => Vec::new(),
            },
        }
    }

    /// The help box: it closes, or quits.
    fn on_help_key(&mut self, key: KeyEvent) {
        if is_ctrl_c(key) {
            self.should_quit = true;
            return;
        }
        match intent_for(key.code) {
            Some(Intent::Quit) => self.should_quit = true,
            Some(Intent::Help | Intent::Escape) => self.overlay = Overlay::None,
            _ => {}
        }
    }

    /// Does what a key of the list of stations stands for.
    fn on_intent(&mut self, intent: Intent) -> Vec<Command> {
        match intent {
            Intent::Quit => self.should_quit = true,
            Intent::Up => self.list.move_selection(-1),
            Intent::Down => self.list.move_selection(1),
            Intent::PageUp => self.list.move_selection(-10),
            Intent::PageDown => self.list.move_selection(10),
            Intent::First => self.list.reset(),
            Intent::Last => self.list.select_last(),
            Intent::Filter => self.overlay = Overlay::Filter,
            Intent::Help => self.overlay = Overlay::Help,
            Intent::Escape => return self.on_escape(),
            // the list is what the background searches have found; one more runs while it is open
            Intent::Devices => {
                self.open_picker();
                return self.search_in_background(true);
            }
            Intent::SearchAgain => {
                self.search = Search::Scanning;
                return vec![Command::Scan];
            }
            Intent::Check => return self.check(false),
            Intent::CheckAll => return self.check(true),
            Intent::Play => return self.with_renderer(App::play_selected),
            Intent::PauseResume => return self.on_pause_key(),
            Intent::Stop => return self.with_renderer(|_| vec![Command::Stop]),
            Intent::VolumeUp => {
                return self.with_renderer(|_| vec![Command::Volume(VOLUME_STEP)]);
            }
            Intent::VolumeDown => {
                return self.with_renderer(|_| vec![Command::Volume(-VOLUME_STEP)]);
            }
            Intent::Mute => {
                let muted = self.playing.as_ref().and_then(|p| p.muted).unwrap_or(false);
                return self.with_renderer(|_| vec![Command::Mute(!muted)]);
            }
        }
        Vec::new()
    }

    /// Esc: while a station loads behind the one that plays it gives it up, otherwise it clears
    /// the filter.
    fn on_escape(&mut self) -> Vec<Command> {
        if self.is_tuning() {
            return self.cancel_switch();
        }
        self.list.filter.clear();
        self.list.reset();
        Vec::new()
    }

    /// Enter: starts the selected station, unless it is on already.
    fn play_selected(&mut self) -> Vec<Command> {
        // the station that is already playing (or starting, or being resumed) is not started
        // again: the user is told on the status line, and nothing happens
        if let Some(station) = self.list.selected_station()
            && let Some(state) = self.already(station)
        {
            // the station that loads behind the one that plays: Enter does not wait for its
            // buffer to fill
            if state == Already::Starting
                && let Playback::Switching(Switch {
                    incoming,
                    handover: None,
                    ..
                }) = &self.playback
                && let Some(live) = &incoming.live
            {
                live.release();
                let text = format!("Going over to {} now", station.name);
                self.info(text);
                return Vec::new();
            }
            let text = format!("{} is already {}", station.name, state.word());
            self.info(text);
            return Vec::new();
        }
        if self.plays_in().is_some() {
            // the stream has gone over already: the old station is only played out
            self.info("Going over to the new station: wait a moment");
            return Vec::new();
        }
        self.list
            .selected_station()
            .cloned()
            .map(|station| self.start(station))
            .into_iter()
            .collect()
    }

    /// `p` pauses what plays and resumes what is paused. The space bar does nothing: it felt like
    /// it started the highlighted station, not like a pause.
    fn on_pause_key(&mut self) -> Vec<Command> {
        // a station that was left paused has nothing loaded: it is started, from live
        if let Playback::Held(url) = &self.playback
            && let Some(station) = self.list.stations.iter().find(|s| s.url == *url).cloned()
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
        self.with_renderer(|app| {
            // a resume shows "Resuming" next to the spinner, with the details staying
            if command == Command::Resume && !matches!(app.playback, Playback::Switching(_)) {
                app.playback = Playback::Resuming;
            }
            app.spinner_frame = 0;
            vec![command]
        })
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

    /// The renderer list: it moves, closes, or picks.
    fn on_picker_key(&mut self, key: KeyEvent, row: usize) -> Vec<Command> {
        let last = self.renderers.len().saturating_sub(1);
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.overlay = Overlay::Picker(row.saturating_sub(1));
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

    /// The filter: letters go to it, the arrow keys move.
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
}
