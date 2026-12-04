//! Drawing the screen.

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, List, ListItem, ListState, Paragraph, Wrap};

use crate::app::App;
use crate::glyphs::Glyphs;

/// Draws the whole screen.
pub fn draw(frame: &mut Frame, app: &App) {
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

fn draw_stations(frame: &mut Frame, app: &App, area: Rect) {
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
    // borders (2), highlight symbol (2), marker and spaces between columns
    let fixed = 4 + 2 + number_width + 2 + 2 + container_width + 2 + format_width + 2 + rate_width;
    let name_width = usize::from(area.width).saturating_sub(fixed).max(10);

    let glyphs = app.glyphs;
    let current = app.playing.as_ref().and_then(|p| p.uri.as_deref());
    let items: Vec<ListItem> = rows
        .iter()
        .map(|(i, name, format, rate, container)| {
            let (i, name, format, rate) = (*i, *name, *format, *rate);
            let station = &app.stations[i];
            let playing = current == Some(station.url.as_str());
            let marker = if playing { glyphs.play } else { " " };
            let dim = Style::new().fg(Color::DarkGray);
            let line = Line::from(vec![
                Span::styled(marker, Style::new().fg(Color::Green)),
                Span::raw(format!(" {:>number_width$}  ", i + 1)),
                Span::raw(format!("{:<name_width$}", truncate(name, name_width))),
                Span::styled(format!("  {container:<container_width$}"), dim),
                Span::styled(format!("  {format:<format_width$}"), dim),
                Span::styled(format!("  {rate:>rate_width$}"), dim),
            ]);
            let mut item = ListItem::new(line);
            if playing {
                item = item.style(Style::new().add_modifier(Modifier::BOLD));
            }
            item
        })
        .collect();
    let list = List::new(items)
        .block(Block::bordered().title(title))
        .highlight_style(Style::new().add_modifier(Modifier::REVERSED))
        .highlight_symbol(format!("{} ", glyphs.cursor));
    let mut state = ListState::default();
    if !visible.is_empty() {
        state.select(Some(app.selected.min(visible.len() - 1)));
    }
    frame.render_stateful_widget(list, area, &mut state);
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
            let (symbol, word) = app.glyphs.state(&p.state);
            let state = word.unwrap_or(p.state.as_str());
            let color = match p.state.as_str() {
                "PLAYING" => Color::Green,
                "PAUSED_PLAYBACK" | "TRANSITIONING" => Color::Yellow,
                "STOPPED" => Color::Red,
                "NO_MEDIA_PRESENT" => Color::DarkGray,
                _ => Color::Reset,
            };
            let mut first = vec![Span::styled(
                format!("{symbol} {state}"),
                Style::new().fg(color),
            )];
            if let Some(title) = &p.title {
                first.push(Span::styled(
                    format!("  {title}"),
                    Style::new().add_modifier(Modifier::BOLD),
                ));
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
        "type to filter   enter keep   esc clear"
    } else {
        "enter play  space pause/resume  s stop  +/- volume  m mute  / filter  d device  r rescan  q quit"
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

    fn render(app: &App, width: u16, height: u16) -> String {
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
        let screen = render(&app(), 100, 12);
        assert!(screen.contains("Stations 1/2"));
        assert!(screen.contains("Jazz FM") && screen.contains("24-bit/96 kHz"));
        assert!(screen.contains("~320 kbps"));
        // only the selected station shows its stream URL
        assert_eq!(screen.matches("http://example.org/jazz").count(), 1);
        assert!(!screen.contains("http://example.org/rock"));
        assert!(screen.contains("Searching for renderers"));
        assert!(screen.contains("space pause/resume"));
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
        let screen = render(&app, 100, 12);
        assert!(screen.contains("Playing"));
        assert!(screen.contains("0:05:58"));
        assert!(screen.contains("Volume ████░░░░░░ 35"));
        assert!(screen.contains("► Playing  Jazz FM"));
        assert!(screen.contains("Quality"));
        assert!(
            screen.contains("► 1  Jazz FM"),
            "the playing station is marked"
        );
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
        let screen = render(&app, 80, 14).replace('\n', "");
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
    fn every_state_has_its_own_symbol_on_screen() {
        for (state, glyph) in [
            ("PLAYING", "►"),
            ("PAUSED_PLAYBACK", "‖"),
            ("STOPPED", "■"),
            ("TRANSITIONING", "…"),
            ("NO_MEDIA_PRESENT", "○"),
        ] {
            let mut app = app();
            app.playing = Some(Playing {
                state: state.to_string(),
                ..Playing::default()
            });
            let screen = render(&app, 90, 14);
            assert!(screen.contains(&format!("│{glyph} ")), "{state}: {screen}");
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
        let screen = render(&app, 90, 14);
        assert!(screen.contains("| Paused"));
        assert!(screen.contains("Volume #####-----"));
        assert!(screen.contains(">   1  Jazz FM"));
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

    #[test]
    fn a_tiny_terminal_does_not_panic() {
        let _ = render(&app(), 10, 3);
        let _ = render(&app(), 1, 1);
    }
}
