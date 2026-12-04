//! Drawing the screen.

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Gauge, List, ListItem, ListState, Paragraph, Wrap};

use crate::app::App;

const ACCENT: Color = Color::Cyan;

/// Draws the whole screen.
pub fn draw(frame: &mut Frame, app: &App) {
    let [body, notice, help] = Layout::vertical([
        Constraint::Min(5),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    let [stations, now] =
        Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)]).areas(body);

    draw_stations(frame, app, stations);
    draw_now_playing(frame, app, now);
    draw_notice(frame, app, notice);
    draw_help(frame, app, help);
    if app.picking {
        draw_picker(frame, app);
    }
}

fn draw_stations(frame: &mut Frame, app: &App, area: Rect) {
    let visible = app.visible();
    let mut title = format!(" Stations ({}) ", visible.len());
    if app.filtering || !app.filter.is_empty() {
        let cursor = if app.filtering { "_" } else { "" };
        title = format!(" Stations ({}) /{}{cursor} ", visible.len(), app.filter);
    }
    let current = app.playing.as_ref().and_then(|p| p.uri.as_deref());
    let items: Vec<ListItem> = visible
        .iter()
        .map(|&i| {
            let station = &app.stations[i];
            let mut spans = vec![
                Span::raw(format!("{:>3}  ", i + 1)),
                Span::raw(&station.name),
            ];
            if let Some(description) = &station.description {
                spans.push(Span::styled(
                    format!("   {description}"),
                    Style::new().fg(Color::DarkGray),
                ));
            }
            let mut item = ListItem::new(Line::from(spans));
            if current == Some(station.url.as_str()) {
                item = item.style(Style::new().fg(ACCENT).add_modifier(Modifier::BOLD));
            }
            item
        })
        .collect();
    let list = List::new(items)
        .block(Block::bordered().title(title))
        .highlight_style(Style::new().add_modifier(Modifier::REVERSED))
        .highlight_symbol("> ");
    let mut state = ListState::default();
    if !visible.is_empty() {
        state.select(Some(app.selected.min(visible.len() - 1)));
    }
    frame.render_stateful_widget(list, area, &mut state);
}

fn draw_now_playing(frame: &mut Frame, app: &App, area: Rect) {
    let title = match app.active_renderer() {
        Some(r) => format!(" {} ({}) ", r.name, r.address),
        None if app.scanning => " Searching for renderers... ".to_string(),
        None => " No renderer ".to_string(),
    };
    let block = Block::bordered().title(title);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let [text, volume] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
    let label = |name: &str| Span::styled(format!("{name:<9}"), Style::new().fg(Color::DarkGray));
    let mut lines = Vec::new();
    match &app.playing {
        Some(p) => {
            let (state, color) = match p.state.as_str() {
                "PLAYING" => ("Playing", Color::Green),
                "PAUSED_PLAYBACK" => ("Paused", Color::Yellow),
                "STOPPED" => ("Stopped", Color::Red),
                "TRANSITIONING" => ("Loading...", Color::Yellow),
                "NO_MEDIA_PRESENT" => ("Nothing loaded", Color::DarkGray),
                other => (other, Color::Reset),
            };
            lines.push(Line::from(vec![
                label("State"),
                Span::styled(state.to_string(), Style::new().fg(color)),
            ]));
            if let Some(title) = &p.title {
                lines.push(Line::from(vec![label("Playing"), Span::raw(title.clone())]));
            }
            if let Some(position) = &p.position {
                let time = match &p.duration {
                    Some(duration) => format!("{position} / {duration}"),
                    None => position.clone(),
                };
                lines.push(Line::from(vec![label("Time"), Span::raw(time)]));
            }
            if let Some(uri) = &p.uri {
                lines.push(Line::from(vec![
                    label("Stream"),
                    Span::styled(uri.clone(), Style::new().fg(Color::DarkGray)),
                ]));
            }
        }
        None if app.active_renderer().is_some() => {
            lines.push(Line::from("Reading the state of the renderer..."));
        }
        None => lines.push(Line::from("Press d to choose a renderer.")),
    }
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), text);

    if let Some(level) = app.playing.as_ref().and_then(|p| p.volume) {
        let muted = app.playing.as_ref().and_then(|p| p.muted) == Some(true);
        let gauge = Gauge::default()
            .gauge_style(Style::new().fg(if muted { Color::DarkGray } else { ACCENT }))
            .percent(u16::from(level.min(100)))
            .label(if muted {
                format!("Volume {level} (muted)")
            } else {
                format!("Volume {level}")
            });
        frame.render_widget(gauge, volume);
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
                logo: None,
                description: Some("24-bit/96 kHz".to_string()),
            },
            Station {
                name: "Rock FM".to_string(),
                url: "http://example.org/rock".to_string(),
                logo: None,
                description: None,
            },
        ];
        App::new(stations, None)
    }

    #[test]
    fn the_stations_and_the_help_are_shown() {
        let screen = render(&app(), 100, 12);
        assert!(screen.contains("Stations (2)"));
        assert!(screen.contains("Jazz FM") && screen.contains("24-bit/96 kHz"));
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
            volume: Some(35),
            muted: Some(false),
            ..Playing::default()
        });
        let screen = render(&app, 100, 12);
        assert!(screen.contains("Playing"));
        assert!(screen.contains("0:05:58"));
        assert!(screen.contains("Volume 35"));
    }

    #[test]
    fn a_tiny_terminal_does_not_panic() {
        let _ = render(&app(), 10, 3);
        let _ = render(&app(), 1, 1);
    }
}
