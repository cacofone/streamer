//! Drawing the screen.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, List, ListItem, ListState, Paragraph};

use crate::app::{App, Overlay, footer_rows, help_groups, key_hints};
use crate::glyphs::Glyphs;
use streamer_core::player::Search;
use streamer_core::stream::live::LiveStatus;
use streamer_core::upnp::TransportState;

mod meters;
mod now_playing;
mod overlays;
mod stations;
#[cfg(test)]
mod tests;

use meters::*;
use now_playing::*;
use overlays::*;
use stations::*;

const DIM: Style = Style::new().fg(Color::DarkGray);
const YELLOW: Style = Style::new().fg(Color::Yellow);
const BOLD: Style = Style::new().add_modifier(Modifier::BOLD);
const GREEN_BOLD: Style = Style::new().fg(Color::Green).add_modifier(Modifier::BOLD);

/// Draws the whole screen.
pub(crate) fn draw(frame: &mut Frame, app: &mut App) {
    let [header, stations, selected, notice, help] = Layout::vertical([
        Constraint::Length(header_height(app, frame.area().width)),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    draw_now_playing(frame, app, header);
    draw_stations(frame, app, stations);
    draw_selected(frame, app, selected);
    draw_notice(frame, app, notice);
    draw_help(frame, app, help);
    if matches!(app.overlay, Overlay::Picker(_)) {
        draw_picker(frame, app);
    }
    if app.overlay == Overlay::Help {
        draw_help_box(frame, app);
    }
}

/// What the container column of a station says: what the stream is, or why it could not be
/// checked.
fn container_text(station: &streamer_core::playlist::Station) -> String {
    match (&station.status, &station.container) {
        (Some(status), _) if status != "ok" => {
            status.split(" (").next().unwrap_or(status).to_string()
        }
        (_, Some(container)) => container.clone(),
        _ => String::new(),
    }
}

/// What the song-information column of a station says: `Track Info` when the stream names its
/// songs, a dash when it does not, and nothing when that is not known (not checked, or a kind of
/// stream that is not looked at).
fn songs_text(station: &streamer_core::playlist::Station) -> &'static str {
    match station.track_info.as_deref() {
        Some("yes") => "Track Info",
        // a dash, in the middle of the column: there is no song information to show
        Some("no") => "-",
        _ => "",
    }
}

/// `text` in a column of `width`: a dash is in the middle of it, anything else is at the left.
fn in_column(text: &str, width: usize) -> String {
    if text == "-" {
        let left = width.saturating_sub(1) / 2;
        let right = width.saturating_sub(1) - left;
        format!("{}-{}", " ".repeat(left), " ".repeat(right))
    } else {
        format!("{text:<width$}")
    }
}

/// Cuts `text` to `width` characters, ending in `…` when something was cut.
fn truncate(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    let kept: String = text.chars().take(width.saturating_sub(1)).collect();
    format!("{kept}…")
}

/// A box of this width and height (at most the screen) in the middle of `area`.
fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}
