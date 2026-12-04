//! Drawing the screen.

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, List, ListItem, ListState, Paragraph, Wrap};

use crate::app::App;
use crate::glyphs::Glyphs;

/// Draws the whole screen.
pub fn draw(frame: &mut Frame, app: &mut App) {
    let [header, stations, selected, notice, help] = Layout::vertical([
        Constraint::Length(6),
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
    if app.picking {
        draw_picker(frame, app);
    }
}

/// `24-bit/192 kHz | ~5580 kbps` as (`24-bit/192 kHz`, `~5580 kbps`).
fn split_quality(description: &str) -> (&str, &str) {
    match description.split_once('|') {
        Some((format, rate)) => (format.trim(), rate.trim()),
        None => (description.trim(), ""),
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

/// Cuts `text` to `width` characters, ending in `…` when something was cut.
fn truncate(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    let kept: String = text.chars().take(width.saturating_sub(1)).collect();
    format!("{kept}…")
}

fn draw_stations(frame: &mut Frame, app: &mut App, area: Rect) {
    let visible = app.visible();
    let position = if visible.is_empty() {
        "0".to_string()
    } else {
        format!("{}", app.selected.min(visible.len() - 1) + 1)
    };
    let mut title = format!(" Stations {position}/{} ", visible.len());
    if visible.len() != app.stations.len() {
        title = format!(
            " Stations {position}/{} of {} ",
            visible.len(),
            app.stations.len()
        );
    }
    if app.filtering || !app.filter.is_empty() {
        let cursor = if app.filtering { "_" } else { "" };
        title.push_str(&format!("/{}{cursor} ", app.filter));
    }

    // the columns are as wide as their widest entry; the name takes what is left over
    let rows: Vec<(usize, &str, &str, &str, String)> = visible
        .iter()
        .map(|&i| {
            let station = &app.stations[i];
            let (format, rate) = split_quality(station.description.as_deref().unwrap_or(""));
            (
                i,
                station.name.as_str(),
                format,
                rate,
                container_text(station),
            )
        })
        .collect();
    let container_width = rows.iter().map(|r| r.4.chars().count()).max().unwrap_or(0);
    let format_width = rows.iter().map(|r| r.2.chars().count()).max().unwrap_or(0);
    let rate_width = rows.iter().map(|r| r.3.chars().count()).max().unwrap_or(0);
    let number_width = app.stations.len().to_string().len();
    // borders (2), highlight symbol (2), the number and the spaces between columns
    let fixed = 4 + number_width + 2 + 2 + container_width + 2 + format_width + 2 + rate_width;
    let name_width = usize::from(area.width).saturating_sub(fixed).max(10);

    let glyphs = app.glyphs;
    // the station that is playing: the one loaded on the renderer, while it plays
    let current = app
        .playing
        .as_ref()
        .filter(|p| p.state == "PLAYING")
        .and_then(|p| p.station_url.as_deref());
    let selected = (!visible.is_empty()).then(|| app.selected.min(visible.len() - 1));
    let items: Vec<ListItem> = rows
        .iter()
        .enumerate()
        .map(|(row, (i, name, format, rate, container))| {
            let (i, name, format, rate) = (*i, *name, *format, *rate);
            let station = &app.stations[i];
            let playing = current == Some(station.url.as_str());
            let highlighted = selected == Some(row);

            // The highlighted row is a white bar with black text. Only the title of the station
            // that plays is another colour on it: green. The rows that are not highlighted have
            // white titles, and green for the one that plays, on the usual background.
            let (name_style, column_style, row_style) = if highlighted {
                let title = if playing {
                    Style::new().fg(Color::Green).add_modifier(Modifier::BOLD)
                } else {
                    Style::new()
                };
                (
                    title,
                    Style::new(),
                    Style::new().fg(Color::Black).bg(Color::White),
                )
            } else {
                let title = if playing {
                    Style::new().fg(Color::Green).add_modifier(Modifier::BOLD)
                } else {
                    Style::new().fg(Color::White)
                };
                (title, Style::new().fg(Color::DarkGray), Style::new())
            };
            let line = Line::from(vec![
                Span::raw(format!("{:>number_width$}  ", i + 1)),
                Span::styled(
                    format!("{:<name_width$}", truncate(name, name_width)),
                    name_style,
                ),
                Span::styled(format!("  {container:<container_width$}"), column_style),
                Span::styled(format!("  {format:<format_width$}"), column_style),
                Span::styled(format!("  {rate:>rate_width$}"), column_style),
            ]);
            ListItem::new(line).style(row_style)
        })
        .collect();
    // two rows of context stay visible above and below the selection while scrolling; the look
    // of the highlighted row is set on the row itself, so no highlight style is used
    let list = List::new(items)
        .block(Block::bordered().title(title))
        .highlight_symbol(format!("{} ", glyphs.cursor))
        .scroll_padding(2);
    // the state is kept in the app: the list scrolls only when the selection reaches the edge
    app.list.select(selected);
    frame.render_stateful_widget(list, area, &mut app.list);
}

/// The full stream URL of the selected station, under the list.
fn draw_selected(frame: &mut Frame, app: &App, area: Rect) {
    let Some(station) = app.selected_station() else {
        return;
    };
    let line = Line::from(vec![
        Span::styled("Stream  ", Style::new().fg(Color::DarkGray)),
        Span::raw(truncate(
            &station.url,
            usize::from(area.width).saturating_sub(8),
        )),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}

fn draw_now_playing(frame: &mut Frame, app: &App, area: Rect) {
    let title = match app.active_renderer() {
        Some(r) => format!(" {} ({}) ", r.name, r.address),
        None if app.scanning => " Searching for renderers... ".to_string(),
        None => " No renderer ".to_string(),
    };
    let mut block = Block::bordered().title(title);
    if let Some(volume) = app.playing.as_ref().and_then(|p| p.volume) {
        let muted = app.playing.as_ref().and_then(|p| p.muted) == Some(true);
        block = block.title(Line::from(volume_text(volume, muted, &app.glyphs)).right_aligned());
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let label = |name: &str| Span::styled(format!("{name:<9}"), Style::new().fg(Color::DarkGray));
    let mut lines = Vec::new();
    match &app.playing {
        Some(p) => {
            // the state is a coloured word, with no symbol
            let state = state_word(&p.state).unwrap_or(p.state.as_str());
            let color = match p.state.as_str() {
                "PLAYING" => Color::Green,
                "PAUSED_PLAYBACK" | "TRANSITIONING" => Color::Yellow,
                "STOPPED" => Color::Red,
                "NO_MEDIA_PRESENT" => Color::DarkGray,
                _ => Color::Reset,
            };
            let playing = p.state == "PLAYING";
            let mut first = vec![Span::styled(state.to_string(), Style::new().fg(color))];
            if let Some(title) = &p.title {
                // the name of the stream that is playing is green too
                let title_style = if playing {
                    Style::new().fg(Color::Green).add_modifier(Modifier::BOLD)
                } else {
                    Style::new().add_modifier(Modifier::BOLD)
                };
                first.push(Span::styled(format!("  {title}"), title_style));
            }
            if let Some(position) = &p.position {
                let time = match &p.duration {
                    Some(duration) => format!("  {position} / {duration}"),
                    None => format!("  {position}"),
                };
                first.push(Span::styled(time, Style::new().fg(Color::DarkGray)));
            }
            lines.push(Line::from(first));
            if let Some(quality) = &p.quality {
                lines.push(Line::from(vec![
                    label("Quality"),
                    Span::raw(quality.clone()),
                ]));
            }
            if let Some(uri) = &p.uri {
                lines.push(Line::from(vec![label("Stream"), Span::raw(uri.clone())]));
            }
        }
        None if app.active_renderer().is_some() => {
            lines.push(Line::from("Reading the state of the renderer..."));
        }
        None => lines.push(Line::from("Press d to choose a renderer.")),
    }
    // the stream URL wraps when it is longer than the screen is wide
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

/// The word for a transport state of a renderer, or `None` for one that is not known.
fn state_word(state: &str) -> Option<&'static str> {
    match state {
        "PLAYING" => Some("Playing"),
        "PAUSED_PLAYBACK" | "PAUSED_RECORDING" => Some("Paused"),
        "STOPPED" => Some("Stopped"),
        "TRANSITIONING" => Some("Loading"),
        "NO_MEDIA_PRESENT" => Some("Nothing loaded"),
        _ => None,
    }
}

/// `Volume ████████░░ 80`, ten cells wide.
fn volume_text(volume: u8, muted: bool, glyphs: &Glyphs) -> String {
    let filled = usize::from(volume.min(100)).div_ceil(10);
    let bar = format!(
        "{}{}",
        glyphs.bar_full.repeat(filled),
        glyphs.bar_empty.repeat(10 - filled)
    );
    if muted {
        format!(" Volume {bar} {volume} (muted) ")
    } else {
        format!(" Volume {bar} {volume} ")
    }
}

fn draw_notice(frame: &mut Frame, app: &App, area: Rect) {
    if app.notice.is_none()
        && let Some((done, total)) = app.checking
    {
        let text = format!("Checking streams: {done}/{total} done (about 7 seconds each)...");
        frame.render_widget(
            Paragraph::new(text).style(Style::new().fg(Color::Yellow)),
            area,
        );
        return;
    }
    if let Some(notice) = &app.notice {
        let color = if notice.error {
            Color::Red
        } else {
            Color::Green
        };
        frame.render_widget(
            Paragraph::new(notice.text.clone()).style(Style::new().fg(color)),
            area,
        );
    }
}

fn draw_help(frame: &mut Frame, app: &App, area: Rect) {
    let text = if app.picking {
        "up/down choose   enter select   esc close"
    } else if app.filtering {
        "type to filter   up/down move   enter keep   esc clear"
    } else {
        "enter play  space pause  s stop  +/- volume  m mute  / filter  c check  C check all  d device  r rescan  q quit"
    };
    frame.render_widget(
        Paragraph::new(text).style(Style::new().fg(Color::DarkGray)),
        area,
    );
}

fn draw_picker(frame: &mut Frame, app: &App) {
    let area = centered(frame.area(), 60, app.renderers.len() as u16 + 2);
    let items: Vec<ListItem> = app
        .renderers
        .iter()
        .map(|r| {
            let model = r.model.as_deref().unwrap_or("");
            ListItem::new(format!("{}  {}  {model}", r.name, r.address))
        })
        .collect();
    let list = List::new(items)
        .block(
            Block::bordered()
                .title(" Renderers ")
                .title_alignment(Alignment::Center),
        )
        .highlight_style(Style::new().add_modifier(Modifier::REVERSED))
        .highlight_symbol("> ");
    let mut state = ListState::default();
    state.select(Some(app.pick.min(app.renderers.len().saturating_sub(1))));
    frame.render_widget(Clear, area);
    frame.render_stateful_widget(list, area, &mut state);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Playing;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use streamer_core::playlist::Station;

    fn render(app: &mut App, width: u16, height: u16) -> String {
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

    fn app() -> App {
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

    #[test]
    fn the_stations_and_the_help_are_shown() {
        let screen = render(&mut app(), 100, 12);
        assert!(screen.contains("Stations 1/2"));
        assert!(screen.contains("Jazz FM") && screen.contains("24-bit/96 kHz"));
        assert!(screen.contains("~320 kbps"));
        // only the selected station shows its stream URL
        assert_eq!(screen.matches("http://example.org/jazz").count(), 1);
        assert!(!screen.contains("http://example.org/rock"));
        assert!(screen.contains("Searching for renderers"));
        assert!(screen.contains("space pause"));
        assert!(screen.contains("c check"));
    }

    #[test]
    fn the_playing_state_and_volume_are_shown() {
        let mut app = app();
        app.playing = Some(Playing {
            state: "PLAYING".to_string(),
            title: Some("Jazz FM".to_string()),
            uri: Some("http://example.org/jazz".to_string()),
            position: Some("0:05:58".to_string()),
            quality: Some("24-bit/96 kHz | ~320 kbps".to_string()),
            volume: Some(35),
            muted: Some(false),
            ..Playing::default()
        });
        let screen = render(&mut app, 100, 12);
        assert!(screen.contains("Playing"));
        assert!(screen.contains("0:05:58"));
        assert!(screen.contains("Volume ████░░░░░░ 35"));
        assert!(screen.contains("Playing  Jazz FM"));
        assert!(screen.contains("Quality"));
        assert!(
            !screen.contains('►'),
            "no play symbol: the name is what is highlighted"
        );
    }

    /// The screen as cells, to look at colours.
    fn render_cells(app: &mut App, width: u16, height: u16) -> ratatui::buffer::Buffer {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| draw(frame, app)).unwrap();
        terminal.backend().buffer().clone()
    }

    /// The colour of the text at the first place where `text` is found on screen, searching the
    /// lines from `from_line` on.
    fn colour_of(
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

    /// The colours and modifiers of the first cell of `text` on screen, from `from_line` on.
    fn style_of(
        cells: &ratatui::buffer::Buffer,
        text: &str,
        from_line: u16,
    ) -> Option<(Color, Color, ratatui::style::Modifier)> {
        for y in from_line..cells.area.height {
            let line: String = (0..cells.area.width)
                .map(|x| cells[(x, y)].symbol().to_string())
                .collect();
            if let Some(at) = line.find(text) {
                let x = line[..at].chars().count() as u16;
                let cell = &cells[(x, y)];
                return Some((cell.fg, cell.bg, cell.modifier));
            }
        }
        None
    }

    fn playing_jazz() -> Playing {
        Playing {
            state: "PLAYING".to_string(),
            title: Some("Jazz FM".to_string()),
            uri: Some("http://example.org/jazz".to_string()),
            station_url: Some("http://example.org/jazz".to_string()),
            ..Playing::default()
        }
    }

    /// The look of the names "Jazz FM" and "Rock FM" for a playing state and a selected row:
    /// (colour of the text, colour of the background) of each.
    fn looks(state: &str, selected: usize) -> ((Color, Color), (Color, Color)) {
        let mut app = app();
        let mut playing = playing_jazz();
        playing.state = state.to_string();
        app.playing = Some(playing);
        app.selected = selected;
        let cells = render_cells(&mut app, 100, 14);
        let look = |name: &str| {
            let (fg, bg, _) = style_of(&cells, name, 6).unwrap();
            (fg, bg)
        };
        (look("Jazz FM"), look("Rock FM"))
    }

    #[test]
    fn a_highlighted_row_is_black_on_white() {
        // Rock FM is the highlighted row and does not play
        let (_, rock) = looks("PLAYING", 1);
        assert_eq!(rock, (Color::Black, Color::White));
        // a station that is loaded but not playing (paused) is a normal row too
        let (jazz, _) = looks("PAUSED_PLAYBACK", 0);
        assert_eq!(jazz, (Color::Black, Color::White));
    }

    #[test]
    fn a_highlighted_row_that_plays_has_a_green_title_on_white() {
        // Jazz FM plays and is highlighted
        let (jazz, _) = looks("PLAYING", 0);
        assert_eq!(jazz, (Color::Green, Color::White));
    }

    #[test]
    fn a_row_that_is_not_highlighted_has_a_white_title() {
        // Rock FM is not highlighted, and does not play
        let (_, rock) = looks("PLAYING", 0);
        assert_eq!(rock.0, Color::White);
        assert_ne!(rock.1, Color::White, "not on the white bar");
    }

    #[test]
    fn a_row_that_is_not_highlighted_and_plays_has_a_green_title() {
        // Jazz FM plays, Rock FM is highlighted
        let (jazz, _) = looks("PLAYING", 1);
        assert_eq!(jazz.0, Color::Green);
        assert_ne!(jazz.1, Color::White, "not on the white bar");
        // paused: not green
        let (jazz_paused, _) = looks("PAUSED_PLAYBACK", 1);
        assert_eq!(jazz_paused.0, Color::White);
    }

    #[test]
    fn the_white_bar_covers_the_whole_row_and_the_rest_is_black_text() {
        let mut app = app();
        app.playing = Some(playing_jazz());
        app.selected = 0;
        let cells = render_cells(&mut app, 100, 14);
        // the quality columns of the highlighted row: black on white, not dimmed
        let (fg, bg, _) = style_of(&cells, "24-bit/96 kHz", 6).unwrap();
        assert_eq!((fg, bg), (Color::Black, Color::White));
        // the mark in front of the row is on the bar too
        let (fg, bg, _) = style_of(&cells, "›", 6).unwrap();
        assert_eq!((fg, bg), (Color::Black, Color::White));
        // and the bar reaches the right edge of the list (inside the border at column 98)
        assert_eq!(cells[(98, 7)].bg, Color::White);
        // a row that is not highlighted keeps its columns dim
        let (fg, bg, _) = style_of(&cells, "Rock FM", 6).unwrap();
        assert_eq!(fg, Color::White);
        assert_ne!(bg, Color::White);
    }

    #[test]
    fn the_playing_station_is_green_and_has_no_symbol() {
        let mut app = app();
        app.playing = Some(Playing {
            state: "PLAYING".to_string(),
            title: Some("Jazz FM".to_string()),
            uri: Some("http://example.org/jazz".to_string()),
            station_url: Some("http://example.org/jazz".to_string()),
            ..Playing::default()
        });
        // move the selection off the playing row, so the highlight does not mix with the colour
        app.selected = 1;
        let cells = render_cells(&mut app, 100, 14);
        // the list starts below the header (6 lines)
        assert_eq!(
            colour_of(&cells, "Jazz FM", 6),
            Some(Color::Green),
            "the playing station"
        );
        assert_eq!(
            colour_of(&cells, "Rock FM", 6),
            Some(Color::Black),
            "the highlighted row: black on the white bar"
        );
        // the name in the header, and the word Playing, are green too
        assert_eq!(colour_of(&cells, "Jazz FM", 0), Some(Color::Green));
        assert_eq!(colour_of(&cells, "Playing", 0), Some(Color::Green));
        let screen = render(&mut app, 100, 14);
        assert!(!screen.contains('►'));
    }

    #[test]
    fn a_relayed_station_is_green_too() {
        // the renderer reports the relay's address; the app knows which station is behind it
        let mut app = app();
        app.playing = Some(Playing {
            state: "PLAYING".to_string(),
            title: Some("Jazz FM".to_string()),
            uri: Some("http://192.168.0.121:44575/token.flac".to_string()),
            station_url: Some("http://example.org/jazz".to_string()),
            ..Playing::default()
        });
        app.selected = 1;
        let cells = render_cells(&mut app, 100, 14);
        assert_eq!(colour_of(&cells, "Jazz FM", 6), Some(Color::Green));
        // Rock FM is the highlighted row
        assert_eq!(colour_of(&cells, "Rock FM", 6), Some(Color::Black));
    }

    #[test]
    fn a_station_that_is_not_in_the_playlist_makes_no_row_green() {
        let mut app = app();
        app.playing = Some(Playing {
            state: "PLAYING".to_string(),
            title: Some("Something else".to_string()),
            uri: Some("http://elsewhere.example/x".to_string()),
            station_url: None,
            ..Playing::default()
        });
        app.selected = 1;
        let cells = render_cells(&mut app, 100, 14);
        // Jazz FM is not highlighted and not playing: a white title, not green
        assert_eq!(colour_of(&cells, "Jazz FM", 6), Some(Color::White));
    }

    #[test]
    fn a_paused_station_is_not_green() {
        let mut app = app();
        app.playing = Some(Playing {
            state: "PAUSED_PLAYBACK".to_string(),
            title: Some("Jazz FM".to_string()),
            uri: Some("http://example.org/jazz".to_string()),
            station_url: Some("http://example.org/jazz".to_string()),
            ..Playing::default()
        });
        app.selected = 1;
        let cells = render_cells(&mut app, 100, 14);
        assert_ne!(colour_of(&cells, "Jazz FM", 0), Some(Color::Green));
    }

    #[test]
    fn a_long_stream_url_is_shown_in_full_in_the_header() {
        let url = format!("http://example.org/{}", "x".repeat(120));
        let mut app = app();
        app.playing = Some(Playing {
            state: "PLAYING".to_string(),
            uri: Some(url.clone()),
            ..Playing::default()
        });
        let screen = render(&mut app, 80, 14).replace('\n', "");
        assert!(screen.contains(&url[..60]));
        assert!(
            screen.contains(&url[url.len() - 20..]),
            "the URL wraps, it is not cut"
        );
    }

    #[test]
    fn quality_is_split_and_text_is_cut_with_an_ellipsis() {
        assert_eq!(
            split_quality("24-bit/192 kHz | ~5580 kbps"),
            ("24-bit/192 kHz", "~5580 kbps")
        );
        assert_eq!(split_quality("FLAC"), ("FLAC", ""));
        assert_eq!(truncate("abcdef", 4), "abc…");
        assert_eq!(truncate("abc", 4), "abc");
    }

    #[test]
    fn every_state_is_a_coloured_word_without_a_symbol() {
        for (state, word, colour) in [
            ("PLAYING", "Playing", Color::Green),
            ("PAUSED_PLAYBACK", "Paused", Color::Yellow),
            ("STOPPED", "Stopped", Color::Red),
            ("TRANSITIONING", "Loading", Color::Yellow),
            ("NO_MEDIA_PRESENT", "Nothing loaded", Color::DarkGray),
        ] {
            let mut app = app();
            app.playing = Some(Playing {
                state: state.to_string(),
                ..Playing::default()
            });
            let cells = render_cells(&mut app, 90, 14);
            assert_eq!(colour_of(&cells, word, 0), Some(colour), "{state}");
            // the word starts the line, with nothing in front of it
            let screen = render(&mut app, 90, 14);
            assert!(screen.contains(&format!("│{word}")), "{state}: {screen}");
            for symbol in ['►', '▸', '‖', '⏸', '■', '⏹', '…', '⠶', '○'] {
                assert!(!screen.contains(symbol), "{state}: found {symbol}");
            }
        }
    }

    #[test]
    fn the_ascii_set_draws_plain_symbols() {
        let mut app = app();
        app.glyphs = Glyphs::ASCII;
        app.playing = Some(Playing {
            state: "PAUSED_PLAYBACK".to_string(),
            volume: Some(50),
            ..Playing::default()
        });
        let screen = render(&mut app, 90, 14);
        assert!(screen.contains("│Paused"));
        assert!(screen.contains("Volume #####-----"));
        assert!(screen.contains("> 1  Jazz FM"));
    }

    #[test]
    fn the_volume_bar_has_ten_blocks() {
        assert_eq!(
            volume_text(0, false, &Glyphs::UNICODE),
            " Volume ░░░░░░░░░░ 0 "
        );
        assert_eq!(
            volume_text(100, true, &Glyphs::UNICODE),
            " Volume ██████████ 100 (muted) "
        );
    }

    /// An app with `count` stations called `Station 01`, `Station 02`, ...
    fn long_list(count: usize) -> App {
        let stations = (1..=count)
            .map(|n| Station {
                name: format!("Station {n:02}"),
                url: format!("http://example.org/{n}"),
                ..Station::default()
            })
            .collect();
        App::new(stations, None)
    }

    /// The numbers of the stations on screen, and the number of the selected one.
    fn visible_numbers(screen: &str) -> (Vec<usize>, Option<usize>) {
        let mut numbers = Vec::new();
        let mut selected = None;
        for line in screen.lines() {
            let Some(at) = line.find("Station ") else {
                continue;
            };
            let Ok(n) = line[at + 8..at + 10].parse::<usize>() else {
                continue;
            };
            if line.contains("› ") {
                selected = Some(n);
            }
            numbers.push(n);
        }
        (numbers, selected)
    }

    fn press(app: &mut App, code: ratatui::crossterm::event::KeyCode) {
        app.on_key(ratatui::crossterm::event::KeyEvent::new(
            code,
            ratatui::crossterm::event::KeyModifiers::NONE,
        ));
    }

    #[test]
    fn moving_up_from_the_bottom_moves_the_selection_and_not_the_list() {
        use ratatui::crossterm::event::KeyCode;
        let mut app = long_list(30);
        // a screen that shows 9 stations at a time
        let (width, height) = (100, 20);
        render(&mut app, width, height);
        press(&mut app, KeyCode::End);
        let (bottom, selected) = visible_numbers(&render(&mut app, width, height));
        assert_eq!(selected, Some(30));
        assert_eq!(bottom.last(), Some(&30), "the last station is in view");
        let top_row = bottom[0];

        // up: the selection moves, the list stays where it is
        press(&mut app, KeyCode::Up);
        let (view, selected) = visible_numbers(&render(&mut app, width, height));
        assert_eq!(selected, Some(29));
        assert_eq!(view[0], top_row, "the list did not jump");

        // many more presses: the selection walks up through the view...
        for _ in 0..3 {
            press(&mut app, KeyCode::Up);
        }
        let (view, selected) = visible_numbers(&render(&mut app, width, height));
        assert_eq!(selected, Some(26));
        assert_eq!(view[0], top_row, "still in view: still no scrolling");

        // ...and the list only scrolls, one row at a time, when it reaches the top
        let mut previous_top = top_row;
        for expected in (1..=25).rev() {
            press(&mut app, KeyCode::Up);
            let (view, selected) = visible_numbers(&render(&mut app, width, height));
            assert_eq!(selected, Some(expected));
            assert!(view.contains(&expected), "the selection is always in view");
            assert!(
                previous_top - view[0] <= 1,
                "the list moves one row at most"
            );
            previous_top = view[0];
        }
        assert_eq!(previous_top, 1);
    }

    #[test]
    fn a_selection_that_is_in_view_does_not_scroll_the_list() {
        use ratatui::crossterm::event::KeyCode;
        let mut app = long_list(30);
        let (width, height) = (100, 20);
        let first = visible_numbers(&render(&mut app, width, height)).0[0];
        for _ in 0..3 {
            press(&mut app, KeyCode::Down);
            let (view, _) = visible_numbers(&render(&mut app, width, height));
            assert_eq!(view[0], first, "going down inside the view does not scroll");
        }
    }

    #[test]
    fn a_new_filter_starts_at_the_top() {
        use ratatui::crossterm::event::KeyCode;
        let mut app = long_list(30);
        press(&mut app, KeyCode::End);
        render(&mut app, 100, 20);
        press(&mut app, KeyCode::Char('/'));
        press(&mut app, KeyCode::Char('2'));
        let (view, selected) = visible_numbers(&render(&mut app, 100, 20));
        assert_eq!(selected, Some(2), "the first match is selected and shown");
        assert_eq!(view[0], 2);
    }

    #[test]
    fn the_progress_of_a_check_is_shown() {
        let mut app = app();
        app.checking = Some((12, 64));
        let screen = render(&mut app, 110, 14);
        assert!(screen.contains("Checking streams: 12/64"));
        // a message has priority over the progress
        app.notice = Some(crate::app::Notice {
            text: "Paused".to_string(),
            error: false,
        });
        let screen = render(&mut app, 110, 14);
        assert!(screen.contains("Paused") && !screen.contains("Checking streams"));
    }

    #[test]
    fn a_tiny_terminal_does_not_panic() {
        let _ = render(&mut app(), 10, 3);
        let _ = render(&mut app(), 1, 1);
    }
}
