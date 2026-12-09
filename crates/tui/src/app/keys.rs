//! The keys. One table says what every key does in the list of stations, and the same table fills
//! the line of hints under the lists and the help box, so that they cannot disagree.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use streamer_core::player::{Command, PauseAction};

use super::{App, Overlay};

/// What a key does in the list of stations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Intent {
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
pub(super) enum Group {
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
pub(crate) fn help_groups(
    arrows: &'static str,
) -> Vec<(&'static str, Vec<(&'static str, &'static str)>)> {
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
pub(crate) fn footer_rows() -> [(&'static str, &'static str); 2] {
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
pub(crate) fn key_hints(app: &App) -> Vec<(&'static str, String)> {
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
            if app.player.is_tuning() {
                hints.push(("Esc", "Cancel".to_string()));
            }
            for binding in BINDINGS {
                let (Some(hint), Label::Text(key)) = (&binding.hint, &binding.label) else {
                    continue;
                };
                let text = match hint {
                    Hint::Text(text) => text.to_string(),
                    // `p` says what it does now: pause while playing, resume when paused
                    Hint::PauseOrResume => match app.player.pause_action() {
                        PauseAction::Pause => "Pause".to_string(),
                        PauseAction::Resume => "Resume".to_string(),
                    },
                };
                hints.push((*key, text));
            }
            hints
        }
    }
}

/// Whether this is Ctrl-C.
fn is_ctrl_c(key: KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c')
}

impl App {
    /// Handles a key and returns what to do on the network. What the player tells meanwhile is
    /// shown.
    pub(crate) fn on_key(&mut self, key: KeyEvent) -> Vec<Command> {
        let commands = self.on_key_only(key);
        self.show_events();
        commands
    }

    fn on_key_only(&mut self, key: KeyEvent) -> Vec<Command> {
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
        let stations = self.player.stations();
        match intent {
            Intent::Quit => self.should_quit = true,
            Intent::Up => self.list.move_selection(-1, stations),
            Intent::Down => self.list.move_selection(1, stations),
            Intent::PageUp => self.list.move_selection(-10, stations),
            Intent::PageDown => self.list.move_selection(10, stations),
            Intent::First => self.list.reset(),
            Intent::Last => self.list.select_last(stations),
            Intent::Filter => self.overlay = Overlay::Filter,
            Intent::Help => self.overlay = Overlay::Help,
            Intent::Escape => return self.on_escape(),
            // the list is what the background searches have found; one more runs while it is open
            Intent::Devices => {
                let commands = self.player.list_renderers();
                if !self.player.renderers().is_empty() {
                    self.overlay = Overlay::Picker(self.player.active().unwrap_or(0));
                }
                return commands;
            }
            Intent::SearchAgain => return self.player.search_again(),
            Intent::Check => {
                return match self.list.selected_index(stations) {
                    Some(index) => self.player.check(&[index]),
                    None => Vec::new(),
                };
            }
            Intent::CheckAll => return self.player.check_all(),
            Intent::Play => {
                let commands = match self.selected_station().cloned() {
                    Some(station) => self.player.play(&station),
                    None => Vec::new(),
                };
                return self.spin_from_start(commands);
            }
            Intent::PauseResume => {
                let commands = self.player.pause_or_resume();
                return self.spin_from_start(commands);
            }
            Intent::Stop => return self.player.stop(),
            Intent::VolumeUp => return self.player.volume_up(),
            Intent::VolumeDown => return self.player.volume_down(),
            Intent::Mute => return self.player.toggle_mute(),
        }
        Vec::new()
    }

    /// A start or a resume shows the spinner from its first frame.
    fn spin_from_start(&mut self, commands: Vec<Command>) -> Vec<Command> {
        if !commands.is_empty() {
            self.spinner_frame = 0;
        }
        commands
    }

    /// Esc: while a station loads behind the one that plays it gives it up, otherwise it clears
    /// the filter.
    fn on_escape(&mut self) -> Vec<Command> {
        if self.player.is_tuning() {
            return self.player.cancel_switch();
        }
        self.list.filter.clear();
        self.list.reset();
        Vec::new()
    }

    /// The renderer list: it moves, closes, or picks.
    fn on_picker_key(&mut self, key: KeyEvent, row: usize) -> Vec<Command> {
        let last = self.player.renderers().len().saturating_sub(1);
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
                return self.player.choose_renderer(row);
            }
            _ => {}
        }
        Vec::new()
    }

    /// The filter: letters go to it, the arrow keys move.
    fn on_filter_key(&mut self, key: KeyEvent) {
        let stations = self.player.stations();
        match key.code {
            // the list can be walked while typing: letters go to the filter, so only the
            // arrow keys move
            KeyCode::Up => self.list.move_selection(-1, stations),
            KeyCode::Down => self.list.move_selection(1, stations),
            KeyCode::PageUp => self.list.move_selection(-10, stations),
            KeyCode::PageDown => self.list.move_selection(10, stations),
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
