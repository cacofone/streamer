//! The state of the terminal UI and what the keys do. No terminal and no network in here, so
//! all of it can be tested.
//!
//! What plays, what is started and what is saved is decided by the [`Player`] of the core: the
//! screen only adds what belongs to it. The state is [`App`], here. What the keys do is in
//! [`keys`] (one table of keys drives the handling and the help), and the message under the lists,
//! with the words for what the player tells, in [`notice`].

mod keys;
mod notice;
#[cfg(test)]
mod tests;

use crate::glyphs::Glyphs;
use streamer_core::config::{SavedRenderer, SavedStation};
#[cfg(test)]
use streamer_core::player::{Command, Msg};
use streamer_core::player::{Event, Player};
use streamer_core::playlist::Station;

use ratatui::widgets::ListState;

pub(crate) use keys::{footer_rows, help_groups, key_hints};
pub(crate) use notice::Notice;

/// What the keys go to, when it is not the list of stations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Overlay {
    #[default]
    None,
    /// The filter is being typed: letters go to it.
    Filter,
    /// The renderer list is open, with this row selected.
    Picker(usize),
    /// The box that lists all the keys.
    Help,
}

/// What narrows the list of stations, and which row is selected. The stations themselves are the
/// player's.
#[derive(Default)]
pub(crate) struct StationList {
    /// Text typed after `/`; only stations whose name contains it are listed.
    pub filter: String,
    /// The selected row of the visible stations.
    pub selected: usize,
    /// The scroll position of the list. It must live as long as the app: a list that starts from
    /// a fresh state on every draw jumps instead of scrolling.
    pub scroll: ListState,
}

impl StationList {
    /// Indices into `stations` of the stations that match the filter.
    pub(crate) fn visible(&self, stations: &[Station]) -> Vec<usize> {
        streamer_core::playlist::matching(stations, &self.filter)
    }

    /// The index into `stations` of the station on the selected row.
    pub(crate) fn selected_index(&self, stations: &[Station]) -> Option<usize> {
        self.visible(stations).get(self.selected).copied()
    }

    /// Back to the top of the list, for when the stations shown have changed.
    pub(crate) fn reset(&mut self) {
        self.selected = 0;
        self.scroll = ListState::default();
    }

    /// Moves the selection, and holds it at the ends.
    pub(crate) fn move_selection(&mut self, by: isize, stations: &[Station]) {
        let last = self.visible(stations).len().saturating_sub(1);
        self.selected = self.selected.saturating_add_signed(by).min(last);
    }

    /// Selects the last row.
    pub(crate) fn select_last(&mut self, stations: &[Station]) {
        self.selected = self.visible(stations).len().saturating_sub(1);
    }

    /// Selects this station and shows all of them, so that the filter does not hide it.
    pub(crate) fn select_index(&mut self, index: usize) {
        self.filter.clear();
        self.selected = index;
    }
}

/// Everything the screen shows.
pub(crate) struct App {
    /// What plays, and what to do next.
    pub player: Player,
    pub list: StationList,
    /// What has the keys besides the list: the filter, the renderer list, the help box.
    pub overlay: Overlay,
    /// Which frame of the spinner is shown; it advances while something is loading.
    pub spinner_frame: usize,
    pub notice: Option<Notice>,
    pub should_quit: bool,
    /// The symbols to draw.
    pub glyphs: Glyphs,
}

impl App {
    /// A new app. `device_hint` picks the renderer without asking once it is found.
    pub(crate) fn new(stations: Vec<Station>, device_hint: Option<String>) -> App {
        App::with_player(Player::new(stations, device_hint))
    }

    /// An app that shows this player.
    pub(crate) fn with_player(player: Player) -> App {
        App {
            player,
            list: StationList::default(),
            overlay: Overlay::None,
            spinner_frame: 0,
            notice: None,
            should_quit: false,
            glyphs: Glyphs::UNICODE,
        }
    }

    /// See [`Player::with_config_path`].
    pub(crate) fn with_config_path(self, path: Option<std::path::PathBuf>) -> App {
        self.map_player(|p| p.with_config_path(path))
    }

    /// See [`Player::with_known_formats`].
    pub(crate) fn with_known_formats(
        self,
        formats: std::collections::BTreeMap<String, streamer_core::config::SavedFormat>,
    ) -> App {
        self.map_player(|p| p.with_known_formats(formats))
    }

    /// See [`Player::with_saved_renderer`].
    pub(crate) fn with_saved_renderer(self, saved: Option<SavedRenderer>) -> App {
        self.map_player(|p| p.with_saved_renderer(saved))
    }

    /// See [`Player::with_saved_station`].
    pub(crate) fn with_saved_station(self, saved: Option<SavedStation>, start: bool) -> App {
        self.map_player(|p| p.with_saved_station(saved, start))
    }

    fn map_player(self, f: impl FnOnce(Player) -> Player) -> App {
        App {
            player: f(self.player),
            ..self
        }
    }

    /// Indices into the stations of the ones that the filter lets through.
    pub(crate) fn visible(&self) -> Vec<usize> {
        self.list.visible(self.player.stations())
    }

    /// The station on the selected row.
    pub(crate) fn selected_station(&self) -> Option<&Station> {
        self.list
            .selected_index(self.player.stations())
            .map(|i| &self.player.stations()[i])
    }

    /// Hands an answer to the player, shows what it tells, and returns what to do next. The
    /// loop goes through the core's `Effects` instead; this is for the tests.
    #[cfg(test)]
    pub(crate) fn on_msg(&mut self, msg: Msg) -> Vec<Command> {
        let commands = self.player.on_msg(msg);
        self.show_events();
        commands
    }

    /// Shows what the player has told since the last time: on the status line, or by opening the
    /// renderer list or selecting a station.
    pub(crate) fn show_events(&mut self) {
        for event in self.player.take_events() {
            match event {
                Event::ChooseRenderer => {
                    self.overlay = Overlay::Picker(self.player.active().unwrap_or(0));
                }
                // the list shows it, and the filter must not hide it
                Event::Selected { index } => self.list.select_index(index),
                event => self.show_event(&event),
            }
        }
    }

    /// Moves time on: a station that is heard now is shown, a notice that has faded away is taken
    /// off, and the spinner moves on by one frame while something is loading.
    pub(crate) fn tick_spinner(&mut self) {
        self.player.tick();
        self.show_events();
        if self.notice.as_ref().is_some_and(|n| n.strength() <= 0.0) {
            self.notice = None;
        }
        if self.player.is_loading() {
            self.spinner_frame = self.spinner_frame.wrapping_add(1);
        }
    }
}
