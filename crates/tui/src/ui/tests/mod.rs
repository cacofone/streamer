use super::*;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use streamer_core::player::Playing;
use streamer_core::playlist::Quality;
use streamer_core::playlist::Station;

mod basics;
mod colours;
mod columns;
mod header;
mod help;
mod incoming;
mod list;
mod meters;
mod picker;
mod song;

pub(super) fn render(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| draw(frame, app)).unwrap();
    let buffer = terminal.backend().buffer().clone();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn app() -> App {
    let stations = vec![
        Station {
            name: "Jazz FM".to_string(),
            url: "http://example.org/jazz".to_string(),
            description: Some("24-bit/96 kHz | ~320 kbps".to_string()),
            ..Station::default()
        },
        Station {
            name: "Rock FM".to_string(),
            url: "http://example.org/rock".to_string(),
            ..Station::default()
        },
    ];
    App::new(stations, None)
}

/// The screen as cells, to look at colours.
pub(super) fn render_cells(app: &mut App, width: u16, height: u16) -> ratatui::buffer::Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| draw(frame, app)).unwrap();
    terminal.backend().buffer().clone()
}

/// The colour of the text at the first place where `text` is found on screen, searching the
/// lines from `from_line` on.
pub(super) fn colour_of(
    cells: &ratatui::buffer::Buffer,
    text: &str,
    from_line: u16,
) -> Option<ratatui::style::Color> {
    for y in from_line..cells.area.height {
        let line: String = (0..cells.area.width)
            .map(|x| cells[(x, y)].symbol().to_string())
            .collect();
        if let Some(at) = line.find(text) {
            let x = line[..at].chars().count() as u16;
            return Some(cells[(x, y)].fg);
        }
    }
    None
}

pub(super) fn playing_jazz() -> Playing {
    Playing {
        state: TransportState::Playing,
        title: Some("Jazz FM".to_string()),
        uri: Some("http://example.org/jazz".to_string()),
        station_url: Some("http://example.org/jazz".to_string()),
        ..Playing::default()
    }
}

/// The text of line `y` of the screen.
pub(super) fn line_of(cells: &ratatui::buffer::Buffer, y: u16) -> String {
    (0..cells.area.width)
        .map(|x| cells[(x, y)].symbol().to_string())
        .collect()
}

pub(super) fn starting(name: &str) -> App {
    let mut app = app();
    app.player.set_starting(name);
    app
}

pub(super) fn showing(state: TransportState) -> App {
    let mut app = app();
    let mut playing = playing_jazz();
    playing.state = state;
    playing.quality = Some(Quality::parse("24-bit/96 kHz | ~320 kbps"));
    playing.container = Some("Ogg FLAC".to_string());
    playing.position = Some("0:05:58".to_string());
    *app.player.playing_mut() = Some(playing);
    app
}

pub(super) fn status(held_ms: u64, ahead_ms: u64) -> LiveStatus {
    LiveStatus {
        buffered: std::time::Duration::from_millis(held_ms + ahead_ms),
        prefill: std::time::Duration::from_secs(5),
        capacity: std::time::Duration::from_secs(20),
        source: None,
        silent_for: None,
    }
}

/// An app that plays Jazz FM with a volume and a buffer.
pub(super) fn with_meters(volume: u8, buffer: LiveStatus) -> App {
    let mut app = showing(TransportState::Playing);
    if let Some(p) = app.player.playing_mut().as_mut() {
        p.volume = Some(volume);
        p.muted = Some(false);
    }
    *app.player.buffer_mut() = Some(buffer);
    app
}

/// The Quality and Stream lines of the top block: the text after each label.
pub(super) fn quality_and_stream(app: &mut App) -> (String, String) {
    let cells = render_cells(app, 100, 14);
    let value = |y: u16, label: &str| {
        let line = line_of(&cells, y);
        let at = line
            .find(label)
            .unwrap_or_else(|| panic!("no {label} on {line:?}"));
        // up to the border, and without the meters at the right
        line[at + label.len()..]
            .trim_end_matches('│')
            .trim()
            .to_string()
    };
    (value(2, "Quality"), value(3, "Stream"))
}

pub(super) fn a_song() -> streamer_core::stream::TrackInfo {
    streamer_core::stream::TrackInfo {
        artist: Some("Thompson Twins".to_string()),
        title: Some("Hold Me Now".to_string()),
        album: Some("Greatest Hits".to_string()),
        date: Some("1996".to_string()),
        genre: Some("Pop Rock".to_string()),
    }
}

/// The text after the Track label.
pub(super) fn track_line(app: &mut App) -> String {
    let line = line_of(&render_cells(app, 110, 14), 4);
    let at = line.find("Track").expect("the Track label");
    line[at + "Track".len()..]
        .trim_end_matches('│')
        .trim()
        .to_string()
}

/// The column where `text` starts on the line, in characters.
pub(super) fn column(line: &str, text: &str) -> Option<usize> {
    line.find(text).map(|b| line[..b].chars().count())
}

/// The column (in characters) where `text` first appears in `line`.
pub(super) fn column_of(line: &str, text: &str) -> usize {
    let byte = line
        .find(text)
        .unwrap_or_else(|| panic!("{text:?} not in {line:?}"));
    line[..byte].chars().count()
}

pub(super) fn lines_of(cells: &ratatui::buffer::Buffer) -> Vec<String> {
    (0..cells.area.height).map(|y| line_of(cells, y)).collect()
}
