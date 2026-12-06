//! Drawing the screen.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, List, ListItem, ListState, Paragraph};

use crate::app::{App, Overlay, Search};
use crate::glyphs::Glyphs;
use streamer_core::stream::live::LiveStatus;
use streamer_core::upnp::TransportState;

/// Draws the whole screen.
pub fn draw(frame: &mut Frame, app: &mut App) {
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

fn draw_stations(frame: &mut Frame, app: &mut App, area: Rect) {
    let visible = app.list.visible();
    let position = if visible.is_empty() {
        "0".to_string()
    } else {
        format!("{}", app.list.selected.min(visible.len() - 1) + 1)
    };
    let mut title = format!(" Stations {position}/{} ", visible.len());
    if visible.len() != app.list.stations.len() {
        title = format!(
            " Stations {position}/{} of {} ",
            visible.len(),
            app.list.stations.len()
        );
    }
    let filtering = app.overlay == Overlay::Filter;
    if filtering || !app.list.filter.is_empty() {
        let cursor = if filtering { "_" } else { "" };
        title.push_str(&format!("/{}{cursor} ", app.list.filter));
    }

    // the columns are as wide as their widest entry; the name takes what is left over
    let rows: Vec<(usize, &str, &str, &str, String, &str)> = visible
        .iter()
        .map(|&i| {
            let station = &app.list.stations[i];
            let (format, rate) = split_quality(station.description.as_deref().unwrap_or(""));
            (
                i,
                station.name.as_str(),
                format,
                rate,
                container_text(station),
                songs_text(station),
            )
        })
        .collect();
    let container_width = rows.iter().map(|r| r.4.chars().count()).max().unwrap_or(0);
    let songs_width = rows.iter().map(|r| r.5.chars().count()).max().unwrap_or(0);
    let format_width = rows.iter().map(|r| r.2.chars().count()).max().unwrap_or(0);
    let rate_width = rows.iter().map(|r| r.3.chars().count()).max().unwrap_or(0);
    let number_width = app.list.stations.len().to_string().len();
    // borders (2), highlight symbol (3), the number up to the name (the name starts at the value
    // column), the spaces between columns and one blank column before the border
    let number_cell = LABEL_WIDTH.max(number_width + 2);
    let fixed = 2
        + 3
        + number_cell
        + 2
        + container_width
        + 2
        + songs_width
        + 2
        + format_width
        + 2
        + rate_width
        + 1;
    let name_width = usize::from(area.width).saturating_sub(fixed).max(10);

    let glyphs = app.glyphs;
    // the station that is playing: the one loaded on the renderer, while it plays
    let current = app
        .playing
        .as_ref()
        .filter(|p| p.state.is_playing())
        .and_then(|p| p.station_url.as_deref());
    let selected = (!visible.is_empty()).then(|| app.list.selected.min(visible.len() - 1));
    let items: Vec<ListItem> = rows
        .iter()
        .enumerate()
        .map(|(row, (i, name, format, rate, container, songs))| {
            let (i, name, format, rate) = (*i, *name, *format, *rate);
            let station = &app.list.stations[i];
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
                Span::raw(format!(
                    "{:>number_width$}{}",
                    i + 1,
                    " ".repeat(number_cell - number_width)
                )),
                Span::styled(
                    format!("{:<name_width$}", truncate(name, name_width)),
                    name_style,
                ),
                Span::styled(format!("  {}", in_column(songs, songs_width)), column_style),
                Span::styled(format!("  {container:<container_width$}"), column_style),
                Span::styled(format!("  {format:<format_width$}"), column_style),
                Span::styled(format!("  {rate:>rate_width$} "), column_style),
            ]);
            ListItem::new(line).style(row_style)
        })
        .collect();
    // two rows of context stay visible above and below the selection while scrolling; the look
    // of the highlighted row is set on the row itself, so no highlight style is used
    let list = List::new(items)
        .block(Block::bordered().title(box_title(title)))
        .highlight_symbol(format!(" {} ", glyphs.cursor))
        .scroll_padding(2);
    // the state is kept in the app: the list scrolls only when the selection reaches the edge
    app.list.scroll.select(selected);
    frame.render_stateful_widget(list, area, &mut app.list.scroll);
}

/// The full stream URL of the selected station, under the list.
fn draw_selected(frame: &mut Frame, app: &App, area: Rect) {
    let Some(station) = app.list.selected_station() else {
        return;
    };
    let line = Line::from(vec![
        Span::raw(" ".repeat(LABEL_COLUMN)),
        Span::styled(
            format!("{:<LABEL_WIDTH$}", "Stream"),
            Style::new().fg(Color::DarkGray),
        ),
        Span::raw(truncate(
            &station.url,
            usize::from(area.width).saturating_sub(VALUE_COLUMN),
        )),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}

/// Columns between the left border of the top block and its text: blank, then a column that
/// holds the spinner while a station loads, then blank.
const HEADER_PADDING: u16 = 3;
/// The top block is never lower than this: a state line, the quality, the stream and the song,
/// in a frame.
const HEADER_MIN_HEIGHT: u16 = 6;
/// The width of the labels (`Quality`, `Stream`) in front of the values of the top block.
const LABEL_WIDTH: usize = 9;
/// The column grid of the screen (0 is the left border): labels, titles and numbers start at
/// `LABEL_COLUMN`, values at `VALUE_COLUMN`.
const LABEL_COLUMN: usize = 1 + HEADER_PADDING as usize;
const VALUE_COLUMN: usize = LABEL_COLUMN + LABEL_WIDTH;

/// The title of a box: two border characters in front, so that the text starts at the label
/// column.
fn box_title(text: String) -> Line<'static> {
    Line::from(vec![Span::raw("\u{2500}\u{2500}"), Span::raw(text)])
}

/// `word` as a cell of the label width, so that what follows starts at the value column; a word
/// that is longer keeps two spaces after it.
fn word_cell(word: &str) -> String {
    let width = word.chars().count();
    if width < LABEL_WIDTH {
        format!("{word:<LABEL_WIDTH$}")
    } else {
        format!("{word}  ")
    }
}

/// How much of the width of the screen the text of the top block can use.
fn header_text_width(screen_width: u16) -> usize {
    usize::from(screen_width.saturating_sub(2 + HEADER_PADDING)).max(1)
}

/// The height of the top block: its lines, which depend on how many the stream URL needs, and
/// the frame around them.
fn header_height(app: &App, screen_width: u16) -> u16 {
    let rows = now_playing_lines(app, header_text_width(screen_width), true).len();
    u16::try_from(rows)
        .unwrap_or(u16::MAX)
        .saturating_add(2)
        .max(HEADER_MIN_HEIGHT)
}

/// The lines of the top block. A stream URL that does not fit is cut into pieces under each
/// other, with the label only on the first, so that it can be read in full.
fn now_playing_lines(app: &App, width: usize, with_output: bool) -> Vec<Line<'static>> {
    let label = |name: &str| {
        Span::styled(
            format!("{name:<LABEL_WIDTH$}"),
            Style::new().fg(Color::DarkGray),
        )
    };
    let margin = || Span::raw(" ".repeat(usize::from(HEADER_PADDING)));
    let dim = Style::new().fg(Color::DarkGray);
    // the spinner sits in the middle one of the three columns: blank, spinner, blank
    let frames = app.glyphs.spinner;
    let frame = frames[app.spinner_frame % frames.len()];
    let yellow = Style::new().fg(Color::Yellow);
    let spinning = |word: &str| {
        vec![
            Span::raw(" "),
            Span::styled(frame, yellow),
            Span::raw(" "),
            Span::styled(word_cell(word), yellow),
        ]
    };

    // The block always has the same three lines: what is going on, and the Quality and the Stream
    // with their labels. What is known about them is filled in; the rest stays empty.
    let (first, quality, container, stream): (
        Vec<Span<'static>>,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    if let Some(name) = app.starting_name() {
        // a station was just asked for: the old state is not shown, but what the playlist says
        // about this station is
        let mut line = spinning("Loading");
        line.push(Span::styled(
            name.to_string(),
            Style::new().add_modifier(Modifier::BOLD),
        ));
        first = line;
        let station = app.list.stations.iter().find(|s| s.name == name);
        quality = station.and_then(|s| s.description.clone());
        container = station.and_then(|s| s.container.clone());
        // The address of the station is not shown: a stream that has to be converted is not
        // played from there, the renderer is given the relay's address instead, and showing one
        // and then the other is only a distraction. The stream shows when the renderer has it.
        stream = None;
    } else if let Some(p) = &app.playing {
        // the state is a coloured word, with no symbol
        let state = state_word(&p.state).unwrap_or(p.state.as_str());
        let color = match p.state {
            TransportState::Playing => Color::Green,
            TransportState::Paused | TransportState::Transitioning => Color::Yellow,
            TransportState::Stopped => Color::Red,
            TransportState::NoMediaPresent => Color::DarkGray,
            _ => Color::Reset,
        };
        let playing = p.state.is_playing();
        // a resume, or a load that the renderer reports, shows the spinner next to the state
        // while the station and its details stay where they are
        let mut line = if app.is_resuming() {
            spinning("Resuming")
        } else if p.state.is_transitioning() {
            spinning("Loading")
        } else {
            vec![
                margin(),
                Span::styled(word_cell(state), Style::new().fg(color)),
            ]
        };
        if let Some(title) = &p.title {
            // the name of the stream that is playing is green too
            let title_style = if playing {
                Style::new().fg(Color::Green).add_modifier(Modifier::BOLD)
            } else {
                Style::new().add_modifier(Modifier::BOLD)
            };
            line.push(Span::styled(title.clone(), title_style));
        }
        if let Some(position) = &p.position {
            let time = match &p.duration {
                Some(duration) => format!("  {position} / {duration}"),
                None => format!("  {position}"),
            };
            line.push(Span::styled(time, dim));
        }
        first = line;
        quality = p.quality.clone();
        container = p.container.clone();
        // the address of the stream the renderer gets never changes and says nothing: the
        // station's own address is what the Stream row shows
        stream = if app.session.is_some() {
            p.station_url.clone()
        } else {
            p.uri.clone()
        };
    } else if app.active_renderer().is_some() {
        first = vec![margin(), Span::raw("Reading the state of the renderer...")];
        (quality, container, stream) = (None, None, None);
    } else {
        first = vec![margin(), Span::raw("Press d to choose a renderer.")];
        (quality, container, stream) = (None, None, None);
    }

    let mut lines = vec![Line::from(first)];

    // Quality: the format, what the stream is, and whether it goes through this computer
    let mut spans = vec![margin(), label("Quality")];
    // what the station is, then what is sent: both start with the name of the format
    let has_container = container.is_some();
    if let Some(container) = container {
        spans.push(Span::styled(container, dim));
    }
    if let Some(quality) = quality {
        let gap = if has_container { " " } else { "" };
        spans.push(Span::raw(format!("{gap}{quality}")));
    }
    if let Some(session) = &app.session
        && app.starting_name().is_none()
        && with_output
    {
        let format = session.format();
        spans.push(Span::styled(
            format!(
                "  {}  {} | {} kbps",
                app.glyphs.flow,
                format.pcm_label(),
                format.kbps()
            ),
            yellow,
        ));
    }
    lines.push(Line::from(spans));

    // Stream: the address, cut into pieces under each other when it does not fit
    let characters: Vec<char> = stream.unwrap_or_default().chars().collect();
    if characters.is_empty() {
        lines.push(Line::from(vec![margin(), label("Stream")]));
    } else {
        let room = width.saturating_sub(LABEL_WIDTH).max(1);
        for (n, piece) in characters.chunks(room).enumerate() {
            let start = if n == 0 {
                label("Stream")
            } else {
                Span::raw(" ".repeat(LABEL_WIDTH))
            };
            lines.push(Line::from(vec![
                margin(),
                start,
                Span::raw(piece.iter().collect::<String>()),
            ]));
        }
    }

    // Track: the song that is heard, and what else the station says about it. While a station
    // starts, the song of the old one is not shown.
    let mut spans = vec![margin(), label("Track")];
    let track = app
        .current_track()
        .filter(|_| app.starting_name().is_none());
    if let Some(track) = track {
        if let Some(headline) = track.headline() {
            spans.push(Span::styled(
                headline,
                Style::new().add_modifier(Modifier::BOLD),
            ));
        }
        if let Some(details) = track.details() {
            spans.push(Span::styled(format!("  {details}"), dim));
        }
    }
    lines.push(Line::from(spans));
    lines
}

/// The rows of the top block that hold the Quality and the Stream lines.
const QUALITY_ROW: usize = 1;
const STREAM_ROW: usize = 2;

/// `line` cut to `max` columns, ending in `…` when something was cut; the styles stay.
fn cut_line(line: Line<'static>, max: usize) -> Line<'static> {
    if line.width() <= max {
        return line;
    }
    if max == 0 {
        return Line::default();
    }
    let mut left = max - 1;
    let mut spans = Vec::new();
    let mut style = Style::new();
    for span in line.spans {
        if left == 0 {
            break;
        }
        let kept: String = span.content.chars().take(left).collect();
        left -= kept.chars().count();
        style = span.style;
        spans.push(Span::styled(kept, style));
    }
    spans.push(Span::styled("\u{2026}", style));
    Line::from(spans)
}

/// The longest name of the station that loads, in its meter.
const NEXT_NAME_WIDTH: usize = 24;

/// The meter of the station that loads behind the one that plays, as a line and its width: the
/// label ` Next <name> `, then the cells and the value of a meter, or, once the stream has gone
/// over, when the station is heard.
fn next_meter(app: &App, incoming: &crate::app::Incoming) -> (Line<'static>, usize) {
    let dim = Style::new().fg(Color::DarkGray);
    let name = truncate(&incoming.name, NEXT_NAME_WIDTH);
    let label_width = 1 + 4 + 1 + name.chars().count() + 1;
    let tail_width = METER_CELLS + METER_VALUE_WIDTH + 2;
    let mut spans = vec![
        Span::raw(" "),
        Span::styled("Next", dim),
        Span::raw(" "),
        Span::styled(
            name,
            Style::new().fg(Color::Green).add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
    ];
    match app.plays_in() {
        Some(wait) => {
            // a full buffer, with the seconds to go on two of its blocks: black on the colour of
            // the bar
            let seconds = wait.as_secs() + u64::from(wait.subsec_millis() > 0);
            let text = format!("{seconds}s");
            let before = METER_CELLS.saturating_sub(text.chars().count()) / 2;
            let after = METER_CELLS.saturating_sub(before + text.chars().count());
            let bar = Style::new().fg(Color::Green);
            spans.push(Span::styled(app.glyphs.bar_full.repeat(before), bar));
            spans.push(Span::styled(
                text,
                Style::new().fg(Color::Black).bg(Color::Green),
            ));
            spans.push(Span::styled(app.glyphs.bar_full.repeat(after), bar));
            spans.push(Span::raw(meter("", 0, "100%", &app.glyphs).2));
        }
        None => {
            let status = incoming.buffer.as_ref();
            let percent = status.map_or(0, LiveStatus::percent);
            let (_, bar, value) = meter(
                "",
                (usize::from(percent) + 5) / 10,
                &format!("{percent}%"),
                &app.glyphs,
            );
            spans.push(Span::styled(
                bar,
                Style::new().fg(status.map_or(Color::Red, buffer_colour)),
            ));
            spans.push(Span::raw(value));
        }
    }
    (Line::from(spans), label_width + tail_width)
}

fn draw_now_playing(frame: &mut Frame, app: &App, area: Rect) {
    let title = match app.active_renderer() {
        Some(r) => format!(" {} ({}) ", r.name, r.address),
        None => match &app.search {
            Search::Connecting(name) => format!(" Connecting to {name}... "),
            Search::Scanning => " Searching for renderers... ".to_string(),
            Search::Merging | Search::Idle => " No renderer ".to_string(),
        },
    };
    // the three columns on the left are part of each line (the state line puts the spinner in
    // the middle one), so the block itself has no padding; the borders hold nothing but the title
    let block = Block::bordered().title(box_title(title));
    let inner = block.inner(area);
    let width = usize::from(inner.width);
    let mut lines = now_playing_lines(app, header_text_width(area.width), true);
    // The meters are at the right end of their rows: the volume on the Quality row, the buffer on
    // the Stream row and the station that loads on the row under it, of the same size and
    // ending at the same place. The Buffer meter is left out when the text of its row would run
    // into it. The text of the other rows gives way: first the output part of the Quality row
    // goes, then what is left is cut, two columns short of the meter.
    let room = |lines: &[Line], row: usize, meter: usize| {
        usize::from(inner.height) > row && lines.get(row).map_or(0, Line::width) + meter < width
    };
    // a meter needs the margin and the label column of its row, a gap, and itself
    let possible = |meter: usize| HEADER_PADDING as usize + LABEL_WIDTH + 2 + meter <= width;
    let mut meters: Vec<(usize, Line)> = Vec::new();
    if let Some(status) = &app.buffer {
        let (label, bar, value) = buffer_parts(status, &app.glyphs);
        let meter_width = label.chars().count() + bar.chars().count() + value.chars().count();
        if room(&lines, STREAM_ROW, meter_width) {
            let meter = Line::from(vec![
                Span::raw(label),
                Span::styled(bar, Style::new().fg(buffer_colour(status))),
                Span::raw(value),
            ]);
            meters.push((STREAM_ROW, meter.right_aligned()));
        }
    }
    if let Some(volume) = app.playing.as_ref().and_then(|p| p.volume) {
        let muted = app.playing.as_ref().and_then(|p| p.muted) == Some(true);
        let text = meter_text(&volume_parts(volume, muted, &app.glyphs));
        let meter_width = text.chars().count();
        if possible(meter_width) && usize::from(inner.height) > QUALITY_ROW {
            if !room(&lines, QUALITY_ROW, meter_width) {
                // without the part that says what is sent
                let shorter = now_playing_lines(app, header_text_width(area.width), false);
                lines[QUALITY_ROW] = shorter[QUALITY_ROW].clone();
            }
            if !room(&lines, QUALITY_ROW, meter_width) {
                let line = std::mem::take(&mut lines[QUALITY_ROW]);
                lines[QUALITY_ROW] = cut_line(line, width.saturating_sub(meter_width + 2));
            }
            meters.push((QUALITY_ROW, Line::from(text).right_aligned()));
        }
    }
    // the station that loads behind the one that plays: under the Buffer meter
    let next_row = STREAM_ROW + 1;
    if let Some(incoming) = app.incoming() {
        let (meter, meter_width) = next_meter(app, incoming);
        if possible(meter_width) && usize::from(inner.height) > next_row && next_row < lines.len() {
            let line = std::mem::take(&mut lines[next_row]);
            lines[next_row] = cut_line(line, width.saturating_sub(meter_width + 2));
            meters.push((next_row, meter.right_aligned()));
        }
    }
    frame.render_widget(block, area);
    frame.render_widget(Paragraph::new(lines), inner);
    for (row, meter) in meters {
        let area = Rect {
            y: inner.y + u16::try_from(row).unwrap_or(0),
            height: 1,
            ..inner
        };
        frame.render_widget(Paragraph::new(meter), area);
    }
}

/// The word for a transport state of a renderer, or `None` for one that is not known.
fn state_word(state: &TransportState) -> Option<&'static str> {
    match state {
        TransportState::Playing => Some("Playing"),
        TransportState::Paused | TransportState::PausedRecording => Some("Paused"),
        TransportState::Stopped => Some("Stopped"),
        TransportState::Transitioning => Some("Loading"),
        TransportState::NoMediaPresent => Some("Nothing loaded"),
        TransportState::Other(_) | TransportState::Unknown => None,
    }
}

/// The cells of a meter: its bar is always ten cells wide.
const METER_CELLS: usize = 10;
/// The width of the value after a meter's bar: `  35`, `100`, `mute`, ` 60%`, `100%`. Every meter
/// has the same width, so that the bars of meters under each other have the same size and end
/// at the same place.
const METER_VALUE_WIDTH: usize = 4;

/// The three parts of a meter, ` Volume `, the bar and ` 35 `, so that the bar can have a colour.
fn meter(label: &str, filled: usize, value: &str, glyphs: &Glyphs) -> (String, String, String) {
    let filled = filled.min(METER_CELLS);
    let bar = format!(
        "{}{}",
        glyphs.bar_full.repeat(filled),
        glyphs.bar_empty.repeat(METER_CELLS - filled)
    );
    (
        format!(" {label} "),
        bar,
        format!(" {value:>METER_VALUE_WIDTH$} "),
    )
}

/// `Volume ████████░░ 80`: the volume of the renderer. Muted, the value reads `mute`.
fn volume_parts(volume: u8, muted: bool, glyphs: &Glyphs) -> (String, String, String) {
    let value = if muted {
        "mute".to_string()
    } else {
        volume.to_string()
    };
    meter(
        "Volume",
        usize::from(volume.min(100)).div_ceil(10),
        &value,
        glyphs,
    )
}

/// `Buffer ██████░░░░ 60%`: how full the buffer of the relay is.
fn buffer_parts(status: &LiveStatus, glyphs: &Glyphs) -> (String, String, String) {
    let percent = status.percent();
    meter(
        "Buffer",
        (usize::from(percent) + 5) / 10,
        &format!("{percent}%"),
        glyphs,
    )
}

/// The colour of the buffer's bar: green while it is well filled, red when it is nearly empty.
fn buffer_colour(status: &LiveStatus) -> Color {
    match status.percent() {
        60..=100 => Color::Green,
        30..=59 => Color::Yellow,
        _ => Color::Red,
    }
}

/// A meter as one string.
fn meter_text(parts: &(String, String, String)) -> String {
    format!("{}{}{}", parts.0, parts.1, parts.2)
}

/// `color` at `strength` (1.0 is the colour itself, 0.0 is gone): while it fades the text moves
/// towards black, which is the background of a dark terminal.
fn faded(color: Color, strength: f32) -> Color {
    if strength >= 1.0 {
        return color;
    }
    let (r, g, b) = match color {
        Color::Red => (205.0, 49.0, 49.0),
        _ => (13.0, 188.0, 121.0),
    };
    let mix = |c: f32| (c * strength.clamp(0.0, 1.0)).round() as u8;
    Color::Rgb(mix(r), mix(g), mix(b))
}

fn draw_notice(frame: &mut Frame, app: &App, area: Rect) {
    if app.notice.is_none()
        && let Some((done, total)) = app.checking
    {
        let text = format!(
            "{}Checking streams: {done}/{total} done (about 7 seconds each)...",
            " ".repeat(LABEL_COLUMN)
        );
        frame.render_widget(
            Paragraph::new(text).style(Style::new().fg(Color::Yellow)),
            area,
        );
        return;
    }
    if let Some(notice) = &app.notice {
        let color = faded(
            if notice.error {
                Color::Red
            } else {
                Color::Green
            },
            notice.strength(),
        );
        frame.render_widget(
            Paragraph::new(format!("{}{}", " ".repeat(LABEL_COLUMN), notice.text))
                .style(Style::new().fg(color)),
            area,
        );
    }
}

fn draw_help(frame: &mut Frame, app: &App, area: Rect) {
    let dim = Style::new().fg(Color::DarkGray);
    // (key, action): the key in the normal colour, what it does dimmed
    let pause = {
        let a = app.pause_key_action();
        let mut c = a.chars();
        c.next()
            .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
            .unwrap_or_default()
    };
    let pairs: Vec<(&str, String)> = if matches!(app.overlay, Overlay::Picker(_)) {
        vec![
            ("Up/Down", "Choose".into()),
            ("Enter", "Select".into()),
            ("Esc", "Close".into()),
        ]
    } else if app.overlay == Overlay::Filter {
        vec![
            ("Type", "Filter".into()),
            ("Up/Down", "Move".into()),
            ("Enter", "Keep".into()),
            ("Esc", "Clear".into()),
        ]
    } else {
        // `p` says what it does now: pause while playing, resume when paused
        let mut pairs = Vec::new();
        // while a station loads behind the one that plays, Esc gives it up
        if app.is_tuning() {
            pairs.push(("Esc", "Cancel".to_string()));
        }
        pairs.extend([
            ("Enter", "Play".into()),
            ("p", pause),
            ("s", "Stop".into()),
            ("+/-", "Volume".into()),
            ("h", "Help".into()),
            ("q", "Quit".into()),
        ]);
        pairs
    };
    let mut spans = vec![Span::raw(" ".repeat(LABEL_COLUMN))];
    for (i, (key, action)) in pairs.into_iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled("  ", dim));
        }
        spans.push(Span::raw(key));
        spans.push(Span::styled(format!(" :{action}"), dim));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// What the help box lists: a heading and, for each key, the key and what it does.
type HelpGroup<'a> = (&'a str, Vec<(&'a str, &'a str)>);

/// The width of the three columns of the help box.
const HELP_COLUMNS: [usize; 3] = [25, 25, 22];
/// The width of the box when the three groups stand side by side.
const HELP_WIDTH: u16 = 80;

/// The box that lists every key, over the screen.
fn draw_help_box(frame: &mut Frame, app: &App) {
    let screen = frame.area();
    let groups: [HelpGroup; 3] = [
        (
            "Playback",
            vec![
                ("Enter", "Play"),
                ("p", "Pause / Resume"),
                ("s", "Stop"),
                ("+/-", "Volume"),
                ("m", "Mute"),
            ],
        ),
        (
            "Stations",
            vec![
                (app.glyphs.arrows, "Move"),
                ("g/G", "First / last"),
                ("Home/End", "First / last"),
                ("/", "Filter"),
                ("c", "Check station"),
                ("C", "Check all"),
            ],
        ),
        (
            "Renderer",
            vec![("d", "Choose device"), ("r", "Search again")],
        ),
    ];
    let dim = Style::new().fg(Color::DarkGray);
    let key_cell = |key: &str| Span::raw(format!("{key:<LABEL_WIDTH$}"));
    let side_by_side = screen.width >= HELP_WIDTH;

    // `body` is the rows that can be left out when the screen is short; `last` stays
    let mut body: Vec<Line> = Vec::new();
    let last: Vec<Line>;
    let width: u16;
    if side_by_side {
        let rows = groups.iter().map(|g| g.1.len()).max().unwrap_or(0);
        let cell = |group: Option<&HelpGroup>, row: usize, column: usize| -> Vec<Span> {
            let room = HELP_COLUMNS[column];
            let (key, text, style) = match group {
                None => ("", "", dim),
                Some((heading, _)) if row == 0 => {
                    return vec![Span::styled(
                        format!("{heading:<room$}"),
                        Style::new().add_modifier(Modifier::BOLD),
                    )];
                }
                Some((_, keys)) => match keys.get(row - 1) {
                    Some((key, text)) => (*key, *text, dim),
                    None => ("", "", dim),
                },
            };
            vec![
                key_cell(key),
                Span::styled(format!("{text:<width$}", width = room - LABEL_WIDTH), style),
            ]
        };
        for row in 0..=rows {
            let mut spans = Vec::new();
            for (column, group) in groups.iter().enumerate() {
                spans.extend(cell(Some(group), row, column));
            }
            body.push(Line::from(spans));
        }
        body.push(Line::default());
        let mut spans = vec![key_cell("q")];
        spans.push(Span::styled(
            format!("{:<width$}", "Quit", width = HELP_COLUMNS[0] - LABEL_WIDTH),
            dim,
        ));
        spans.push(key_cell("h ? Esc"));
        spans.push(Span::styled("Close this help", dim));
        last = vec![Line::from(spans)];
        width = HELP_WIDTH;
    } else {
        for (n, (heading, keys)) in groups.iter().enumerate() {
            if n > 0 {
                body.push(Line::default());
            }
            body.push(Line::styled(
                heading.to_string(),
                Style::new().add_modifier(Modifier::BOLD),
            ));
            for (key, text) in keys {
                body.push(Line::from(vec![
                    key_cell(key),
                    Span::styled(text.to_string(), dim),
                ]));
            }
        }
        body.push(Line::default());
        last = vec![
            Line::from(vec![key_cell("q"), Span::styled("Quit", dim)]),
            Line::from(vec![
                key_cell("h ? Esc"),
                Span::styled("Close this help", dim),
            ]),
        ];
        let widest = body.iter().chain(&last).map(Line::width).max().unwrap_or(0);
        // two borders, the margin on the left (as in the top block) and a little on the right
        width = u16::try_from(widest + 2 + 2 + 2).unwrap_or(u16::MAX);
    }

    // a blank row above and below when there is room; a short screen loses rows from the body
    let room = usize::from(screen.height.saturating_sub(2));
    let padded = body.len() + last.len() + 2 <= room;
    if !padded {
        body.truncate(room.saturating_sub(last.len()));
    }
    let mut lines: Vec<Line> = Vec::new();
    if padded {
        lines.push(Line::default());
    }
    lines.extend(body);
    lines.extend(last);
    if padded {
        lines.push(Line::default());
    }
    let height = u16::try_from(lines.len() + 2).unwrap_or(u16::MAX);
    let area = centered(screen, width, height);
    let block = Block::bordered().title(box_title(" Keys ".to_string()));
    let inner = block.inner(area);
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);
    // the content starts three columns in from the border, like the top block
    let text = Rect {
        x: inner.x + 2,
        width: inner.width.saturating_sub(2),
        ..inner
    };
    frame.render_widget(Paragraph::new(lines), text);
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
            Block::bordered().title(box_title(
                if app.is_searching() {
                    " Renderers (searching...) "
                } else {
                    " Renderers "
                }
                .to_string(),
            )),
        )
        .highlight_style(Style::new().add_modifier(Modifier::REVERSED))
        .highlight_symbol("> ");
    let mut state = ListState::default();
    let row = match app.overlay {
        Overlay::Picker(row) => row,
        _ => 0,
    };
    state.select(Some(row.min(app.renderers.len().saturating_sub(1))));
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
        assert!(screen.contains("p :Resume"), "nothing plays yet");
        assert!(!screen.contains("space"));
        assert!(screen.contains("h :Help"));
    }

    #[test]
    fn the_playing_state_and_volume_are_shown() {
        let mut app = app();
        app.playing = Some(Playing {
            state: TransportState::Playing,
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
        assert!(screen.contains("Volume ████░░░░░░   35"));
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
            state: TransportState::Playing,
            title: Some("Jazz FM".to_string()),
            uri: Some("http://example.org/jazz".to_string()),
            station_url: Some("http://example.org/jazz".to_string()),
            ..Playing::default()
        }
    }

    /// The look of the names "Jazz FM" and "Rock FM" for a playing state and a selected row:
    /// (colour of the text, colour of the background) of each.
    fn looks(state: TransportState, selected: usize) -> ((Color, Color), (Color, Color)) {
        let mut app = app();
        let mut playing = playing_jazz();
        playing.state = state;
        app.playing = Some(playing);
        app.list.selected = selected;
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
        let (_, rock) = looks(TransportState::Playing, 1);
        assert_eq!(rock, (Color::Black, Color::White));
        // a station that is loaded but not playing (paused) is a normal row too
        let (jazz, _) = looks(TransportState::Paused, 0);
        assert_eq!(jazz, (Color::Black, Color::White));
    }

    #[test]
    fn a_highlighted_row_that_plays_has_a_green_title_on_white() {
        // Jazz FM plays and is highlighted
        let (jazz, _) = looks(TransportState::Playing, 0);
        assert_eq!(jazz, (Color::Green, Color::White));
    }

    #[test]
    fn a_row_that_is_not_highlighted_has_a_white_title() {
        // Rock FM is not highlighted, and does not play
        let (_, rock) = looks(TransportState::Playing, 0);
        assert_eq!(rock.0, Color::White);
        assert_ne!(rock.1, Color::White, "not on the white bar");
    }

    #[test]
    fn a_row_that_is_not_highlighted_and_plays_has_a_green_title() {
        // Jazz FM plays, Rock FM is highlighted
        let (jazz, _) = looks(TransportState::Playing, 1);
        assert_eq!(jazz.0, Color::Green);
        assert_ne!(jazz.1, Color::White, "not on the white bar");
        // paused: not green
        let (jazz_paused, _) = looks(TransportState::Paused, 1);
        assert_eq!(jazz_paused.0, Color::White);
    }

    #[test]
    fn the_white_bar_covers_the_whole_row_and_the_rest_is_black_text() {
        let mut app = app();
        app.playing = Some(playing_jazz());
        app.list.selected = 0;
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
            state: TransportState::Playing,
            title: Some("Jazz FM".to_string()),
            uri: Some("http://example.org/jazz".to_string()),
            station_url: Some("http://example.org/jazz".to_string()),
            ..Playing::default()
        });
        // move the selection off the playing row, so the highlight does not mix with the colour
        app.list.selected = 1;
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
            state: TransportState::Playing,
            title: Some("Jazz FM".to_string()),
            uri: Some("http://192.168.0.121:44575/token.flac".to_string()),
            station_url: Some("http://example.org/jazz".to_string()),
            ..Playing::default()
        });
        app.list.selected = 1;
        let cells = render_cells(&mut app, 100, 14);
        assert_eq!(colour_of(&cells, "Jazz FM", 6), Some(Color::Green));
        // Rock FM is the highlighted row
        assert_eq!(colour_of(&cells, "Rock FM", 6), Some(Color::Black));
    }

    #[test]
    fn a_station_that_is_not_in_the_playlist_makes_no_row_green() {
        let mut app = app();
        app.playing = Some(Playing {
            state: TransportState::Playing,
            title: Some("Something else".to_string()),
            uri: Some("http://elsewhere.example/x".to_string()),
            station_url: None,
            ..Playing::default()
        });
        app.list.selected = 1;
        let cells = render_cells(&mut app, 100, 14);
        // Jazz FM is not highlighted and not playing: a white title, not green
        assert_eq!(colour_of(&cells, "Jazz FM", 6), Some(Color::White));
    }

    #[test]
    fn a_paused_station_is_not_green() {
        let mut app = app();
        app.playing = Some(Playing {
            state: TransportState::Paused,
            title: Some("Jazz FM".to_string()),
            uri: Some("http://example.org/jazz".to_string()),
            station_url: Some("http://example.org/jazz".to_string()),
            ..Playing::default()
        });
        app.list.selected = 1;
        let cells = render_cells(&mut app, 100, 14);
        assert_ne!(colour_of(&cells, "Jazz FM", 0), Some(Color::Green));
    }

    #[test]
    fn a_long_stream_url_is_shown_in_full_in_the_header() {
        let url = format!("http://example.org/{}", "x".repeat(120));
        let mut app = app();
        app.playing = Some(Playing {
            state: TransportState::Playing,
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
            (TransportState::Playing, "Playing", Color::Green),
            (TransportState::Paused, "Paused", Color::Yellow),
            (TransportState::Stopped, "Stopped", Color::Red),
            (TransportState::Transitioning, "Loading", Color::Yellow),
            (
                TransportState::NoMediaPresent,
                "Nothing loaded",
                Color::DarkGray,
            ),
        ] {
            let mut app = app();
            app.playing = Some(Playing {
                state: state.clone(),
                ..Playing::default()
            });
            let cells = render_cells(&mut app, 90, 14);
            assert_eq!(colour_of(&cells, word, 0), Some(colour), "{state}");
            // three columns before the word: blank, blank, blank; while loading the middle one
            // holds the spinner
            let screen = render(&mut app, 90, 14);
            let start = if state == TransportState::Transitioning {
                format!("│ ⠋ {word}")
            } else {
                format!("│   {word}")
            };
            assert!(screen.contains(&start), "{state}: {screen}");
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
            state: TransportState::Paused,
            volume: Some(50),
            ..Playing::default()
        });
        let screen = render(&mut app, 90, 14);
        assert!(screen.contains("│   Paused"));
        assert!(screen.contains("Volume #####-----   50"));
        assert!(screen.contains("> 1        Jazz FM"));
    }

    #[test]
    fn the_volume_bar_has_ten_blocks() {
        let text = |v, muted| meter_text(&volume_parts(v, muted, &Glyphs::UNICODE));
        assert_eq!(text(0, false), " Volume ░░░░░░░░░░    0 ");
        assert_eq!(text(35, false), " Volume ████░░░░░░   35 ");
        assert_eq!(text(100, false), " Volume ██████████  100 ");
        // muted: the bar is as it was, and the value says so
        assert_eq!(text(100, true), " Volume ██████████ mute ");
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
        app.notice = Some(crate::app::Notice::new("Paused".to_string(), false));
        let screen = render(&mut app, 110, 14);
        assert!(screen.contains("Paused") && !screen.contains("Checking streams"));
    }

    /// The text of line `y` of the screen.
    fn line_of(cells: &ratatui::buffer::Buffer, y: u16) -> String {
        (0..cells.area.width)
            .map(|x| cells[(x, y)].symbol().to_string())
            .collect()
    }

    #[test]
    fn the_top_block_has_three_spaces_of_padding_on_the_left() {
        let mut app = app();
        let mut playing = playing_jazz();
        playing.quality = Some("24-bit/96 kHz | ~320 kbps".to_string());
        playing.container = Some("Ogg FLAC".to_string());
        app.playing = Some(playing);
        let cells = render_cells(&mut app, 100, 14);
        for (y, text) in [(1, "Playing"), (2, "Quality"), (3, "Stream")] {
            let line = line_of(&cells, y);
            assert!(
                line.starts_with(&format!("│   {text}")),
                "line {y} is {line:?}"
            );
        }
        // exactly three: not four
        assert!(!line_of(&cells, 1).starts_with("│    P"));
    }

    #[test]
    fn the_top_block_is_six_rows_high_with_no_blank_row_at_the_end() {
        let mut app = app();
        let mut playing = playing_jazz();
        playing.quality = Some("24-bit/96 kHz | ~320 kbps".to_string());
        app.playing = Some(playing);
        let cells = render_cells(&mut app, 100, 14);
        // rows 0 to 5: border, state, quality, stream, track, border; the list begins right below
        assert!(
            line_of(&cells, 5).starts_with('└'),
            "{}",
            line_of(&cells, 5)
        );
        assert!(
            line_of(&cells, 6).contains("Stations"),
            "{}",
            line_of(&cells, 6)
        );
        // the last row of the block is the song's line: not an empty one
        assert!(line_of(&cells, 4).contains("Track"));
    }

    #[test]
    fn the_top_block_grows_only_for_a_stream_url_that_needs_more_rows() {
        let url = format!("http://example.org/{}", "x".repeat(120));
        let mut app = app();
        app.playing = Some(Playing {
            state: TransportState::Playing,
            quality: Some("16-bit/44.1 kHz".to_string()),
            uri: Some(url.clone()),
            ..Playing::default()
        });
        let cells = render_cells(&mut app, 80, 20);
        // the URL is under the label, then under itself (indented to the same column), in full
        let mut found = String::new();
        let mut y = 3;
        // the lines of the stream, up to the song's line
        while !line_of(&cells, y).starts_with("│   Track") {
            let line = line_of(&cells, y);
            let text = line.trim_start_matches('│').trim().to_string();
            found.push_str(
                text.trim_start_matches("Stream")
                    .trim_end_matches('│')
                    .trim(),
            );
            y += 1;
        }
        assert_eq!(found.replace(['│', ' '], ""), url);
        assert!(
            y > 4,
            "more rows than the usual block, whose song's line is row 4"
        );
        // the continuation lines are indented to the column of the value
        let second = line_of(&cells, 4);
        assert!(
            second.starts_with(&format!("│   {}", " ".repeat(9))),
            "{second:?}"
        );
        // and the list is still right below the block, after the song's line and the border
        assert!(line_of(&cells, y + 1).starts_with('└'));
        assert!(line_of(&cells, y + 2).contains("Stations"));
    }

    #[test]
    fn the_container_is_shown_next_to_the_quality() {
        let mut app = app();
        let mut playing = playing_jazz();
        playing.quality = Some("24-bit/96 kHz | ~320 kbps".to_string());
        playing.container = Some("Ogg FLAC".to_string());
        app.playing = Some(playing);
        let cells = render_cells(&mut app, 100, 14);
        let line = line_of(&cells, 2);
        assert!(
            line.contains("Ogg FLAC 24-bit/96 kHz | ~320 kbps"),
            "{line:?}"
        );
    }

    fn starting(name: &str) -> App {
        let mut app = app();
        app.set_starting(name);
        app
    }

    #[test]
    fn while_a_station_starts_the_spinner_is_in_the_second_column() {
        let mut app = starting("Jazz FM");
        let cells = render_cells(&mut app, 100, 14);
        let line = line_of(&cells, 1);
        // border, then: blank, spinner, blank, and the text
        assert!(line.starts_with("│ ⠋ Loading  Jazz FM"), "{line:?}");
        // the spinner is in column 2 of the three: exactly one cell in from the padding start
        let chars: Vec<char> = line.chars().collect();
        assert_eq!((chars[1], chars[2], chars[3]), (' ', '⠋', ' '));
        assert_eq!(chars[4], 'L');
        // the spinner and the word are yellow
        assert_eq!(colour_of(&cells, "⠋", 1), Some(Color::Yellow));
        assert_eq!(colour_of(&cells, "Loading", 1), Some(Color::Yellow));
    }

    #[test]
    fn the_spinner_turns_one_frame_at_a_time_and_goes_round() {
        let mut app = starting("Jazz FM");
        let frames = app.glyphs.spinner;
        let mut seen = Vec::new();
        for _ in 0..frames.len() + 1 {
            let line = line_of(&render_cells(&mut app, 100, 14), 1);
            seen.push(line.chars().nth(2).unwrap().to_string());
            app.tick_spinner();
        }
        // every frame once, in order, and then the first again
        assert_eq!(&seen[..frames.len()], frames);
        assert_eq!(seen[frames.len()], frames[0]);
    }

    #[test]
    fn nothing_spins_when_nothing_is_loading() {
        let mut app = app();
        app.playing = Some(playing_jazz());
        let before = app.spinner_frame;
        app.tick_spinner();
        assert_eq!(app.spinner_frame, before, "the spinner stands still");
        let line = line_of(&render_cells(&mut app, 100, 14), 1);
        assert!(line.starts_with("│   Playing"), "{line:?}");
    }

    #[test]
    fn the_loading_line_replaces_the_old_state_of_the_renderer() {
        // the renderer was paused with another station; Jazz FM was just asked for
        let mut app = starting("Jazz FM");
        let mut old = playing_jazz();
        old.state = TransportState::Paused;
        old.title = Some("Old Station".to_string());
        old.quality = Some("16-bit/44.1 kHz".to_string());
        app.playing = Some(old);
        let screen = render(&mut app, 100, 14);
        assert!(screen.contains("Loading  Jazz FM"));
        assert!(!screen.contains("Paused") && !screen.contains("Old Station"));
        // the labels are there, but nothing of the old stream is in them
        assert!(screen.contains("Quality") && screen.contains("Stream"));
        assert!(
            !screen.contains("16-bit/44.1 kHz"),
            "no details of the old stream"
        );
        assert!(
            !screen.contains("http://example.org/jazz?old"),
            "nor its address"
        );
        // the block keeps its height, so that the list below does not jump
        let cells = render_cells(&mut app, 100, 14);
        assert!(line_of(&cells, 6).contains("Stations"));
    }

    fn showing(state: TransportState) -> App {
        let mut app = app();
        let mut playing = playing_jazz();
        playing.state = state;
        playing.quality = Some("24-bit/96 kHz | ~320 kbps".to_string());
        playing.container = Some("Ogg FLAC".to_string());
        playing.position = Some("0:05:58".to_string());
        app.playing = Some(playing);
        app
    }

    /// The station, quality and stream of Jazz FM are all on the screen.
    fn assert_details_shown(screen: &str) {
        assert!(screen.contains("Jazz FM"), "{screen}");
        assert!(
            screen.contains("Quality  Ogg FLAC 24-bit/96 kHz | ~320 kbps"),
            "{screen}"
        );
        assert!(
            screen.contains("Stream   http://example.org/jazz"),
            "{screen}"
        );
    }

    #[test]
    fn a_paused_station_keeps_all_its_details_on_the_screen() {
        let mut app = showing(TransportState::Paused);
        let screen = render(&mut app, 100, 14);
        assert!(screen.contains("│   Paused   Jazz FM"), "{screen}");
        assert_details_shown(&screen);
    }

    #[test]
    fn resuming_shows_a_spinner_and_the_details_stay() {
        let mut app = showing(TransportState::Paused);
        app.set_resuming();
        let screen = render(&mut app, 100, 14);
        assert!(screen.contains("│ ⠋ Resuming Jazz FM"), "{screen}");
        assert_details_shown(&screen);
        assert!(!screen.contains("Loading"), "a resume is not a load");
        let cells = render_cells(&mut app, 100, 14);
        assert_eq!(colour_of(&cells, "Resuming", 1), Some(Color::Yellow));
    }

    #[test]
    fn a_load_that_the_renderer_reports_keeps_the_details_too() {
        let mut app = showing(TransportState::Transitioning);
        let screen = render(&mut app, 100, 14);
        assert!(screen.contains("│ ⠋ Loading  Jazz FM"), "{screen}");
        assert_details_shown(&screen);
    }

    #[test]
    fn only_a_station_that_was_just_asked_for_takes_over_the_block() {
        // pressing Enter: the old details are gone, because they are about another station
        let mut app = showing(TransportState::Paused);
        app.set_starting("Rock FM");
        let screen = render(&mut app, 100, 14);
        assert!(screen.contains("Loading  Rock FM"));
        // the labels stay, and the old station's values are gone
        assert!(screen.contains("Quality") && screen.contains("Stream"));
        assert!(!screen.contains("24-bit/96 kHz | ~320 kbps"));
        assert!(!screen.contains("│   Stream   http://example.org/jazz"));
    }

    #[test]
    fn the_spinner_turns_while_resuming_too() {
        let mut app = showing(TransportState::Paused);
        app.set_resuming();
        let first = line_of(&render_cells(&mut app, 100, 14), 1);
        app.tick_spinner();
        let second = line_of(&render_cells(&mut app, 100, 14), 1);
        assert_ne!(first.chars().nth(2), second.chars().nth(2));
    }

    #[test]
    fn the_ascii_spinner_is_plain_characters() {
        let mut app = starting("Jazz FM");
        app.glyphs = Glyphs::ASCII;
        let line = line_of(&render_cells(&mut app, 100, 14), 1);
        assert!(line.starts_with("│ | Loading"), "{line:?}");
    }

    /// The line of key hints at the bottom of the screen.
    fn hint_line(app: &mut App) -> String {
        let cells = render_cells(app, 140, 14);
        line_of(&cells, 13)
    }

    #[test]
    fn the_key_hint_says_p_pause_while_playing_and_p_resume_when_paused() {
        let mut app = app();
        app.playing = Some(playing_jazz());
        let line = hint_line(&mut app);
        assert!(line.contains("p :Pause"), "{line:?}");
        assert!(!line.contains("p :Resume"));

        let mut paused = playing_jazz();
        paused.state = TransportState::Paused;
        app.playing = Some(paused);
        let line = hint_line(&mut app);
        assert!(line.contains("p :Resume"), "{line:?}");
        assert!(!line.contains("p :Pause"));

        // and the space bar is not mentioned
        assert!(!line.contains("space"));
    }

    fn status(held_ms: u64, ahead_ms: u64) -> LiveStatus {
        LiveStatus {
            buffered: std::time::Duration::from_millis(held_ms + ahead_ms),
            prefill: std::time::Duration::from_secs(5),
            source: None,
            silent_for: None,
        }
    }

    /// An app that plays Jazz FM with a volume and a buffer.
    fn with_meters(volume: u8, buffer: LiveStatus) -> App {
        let mut app = showing(TransportState::Playing);
        if let Some(p) = app.playing.as_mut() {
            p.volume = Some(volume);
            p.muted = Some(false);
        }
        app.buffer = Some(buffer);
        app
    }

    #[test]
    fn the_buffer_meter_shows_how_full_the_buffer_is() {
        // 3 s held back and 2 s sent ahead of 5 s wanted: full
        let mut app = with_meters(35, status(3000, 2000));
        let line = line_of(&render_cells(&mut app, 100, 14), 3);
        assert!(line.contains("Buffer ██████████ 100% "), "{line:?}");
        // half
        let mut app = with_meters(35, status(1500, 1000));
        let line = line_of(&render_cells(&mut app, 100, 14), 3);
        assert!(line.contains("Buffer █████░░░░░  50% "), "{line:?}");
        // empty
        let mut app = with_meters(35, status(0, 0));
        let line = line_of(&render_cells(&mut app, 100, 14), 3);
        assert!(line.contains("Buffer ░░░░░░░░░░   0% "), "{line:?}");
        // more than wanted still reads as full
        let mut app = with_meters(35, status(9000, 2000));
        assert!(line_of(&render_cells(&mut app, 100, 14), 3).contains("100%"));
    }

    #[test]
    fn the_buffer_meter_reads_in_steps_of_ten() {
        // 5 seconds are wanted; each case is held back audio in milliseconds and what it reads,
        // always rounded up to the next multiple of 10
        for (held, shown) in [
            (0, "  0%"),
            (40, " 10%"),
            (500, " 10%"),
            (510, " 20%"),
            (2850, " 60%"),
            (2900, " 60%"),
            (4500, " 90%"),
            (4510, "100%"),
            (4760, "100%"),
            (9000, "100%"),
        ] {
            let mut app = with_meters(35, status(held, 0));
            let line = line_of(&render_cells(&mut app, 100, 14), 3);
            assert!(line.contains(&format!("{shown} ")), "{held} ms: {line:?}");
            let digits: String = shown.chars().filter(char::is_ascii_digit).collect();
            assert_eq!(digits.parse::<u32>().unwrap() % 10, 0, "{shown}");
        }
    }

    #[test]
    fn the_volume_ends_the_quality_row_and_the_buffer_the_stream_row_in_the_same_size() {
        let mut app = with_meters(35, status(1500, 1000));
        let cells = render_cells(&mut app, 100, 14);
        // the border is row 0 of the screen: Quality is the third row, Stream the fourth
        let volume = line_of(&cells, 2);
        let buffer = line_of(&cells, 3);
        let at = |line: &str, text: &str| {
            line.chars()
                .take_while(|_| true)
                .collect::<Vec<_>>()
                .windows(text.chars().count())
                .position(|w| w.iter().collect::<String>() == text)
        };
        // the labels, the bars and the values start at the same columns
        assert_eq!(
            at(&volume, "Volume"),
            at(&buffer, "Buffer"),
            "\n{volume}\n{buffer}"
        );
        assert_eq!(
            at(&volume, "████░"),
            at(&buffer, "█████"),
            "\n{volume}\n{buffer}"
        );
        // and they end at the same column: the same length and the same right edge
        let end = |line: &str| {
            line.trim_end_matches('│')
                .trim_end_matches('┐')
                .chars()
                .count()
        };
        assert_eq!(end(&volume), end(&buffer), "\n{volume}\n{buffer}");
        // a meter has ten cells, in both
        assert_eq!(volume.matches(['█', '░']).count(), 10);
        assert_eq!(buffer.matches(['█', '░']).count(), 10);
    }

    #[test]
    fn the_meters_stay_the_same_size_when_the_numbers_change_length() {
        for (volume, held) in [(5, 0), (35, 400), (100, 3000)] {
            let mut app = with_meters(volume, status(held, 0));
            let cells = render_cells(&mut app, 100, 14);
            let at = |line: String, text: &str| line.find(text).map(|b| line[..b].chars().count());
            assert_eq!(
                at(line_of(&cells, 2), "Volume"),
                at(line_of(&cells, 3), "Buffer"),
                "volume {volume}, buffer held {held} ms"
            );
        }
        // muted too
        let mut app = with_meters(100, status(3000, 2000));
        if let Some(p) = app.playing.as_mut() {
            p.muted = Some(true);
        }
        let cells = render_cells(&mut app, 100, 14);
        assert!(line_of(&cells, 2).contains("Volume ██████████ mute "));
        let at = |line: String, text: &str| line.find(text).map(|b| line[..b].chars().count());
        assert_eq!(
            at(line_of(&cells, 2), "Volume"),
            at(line_of(&cells, 3), "Buffer")
        );
    }

    #[test]
    fn the_title_says_which_saved_renderer_is_being_connected_to() {
        let mut app = app();
        app.renderers.clear();
        app.active = None;
        app.search = crate::app::Search::Connecting("Living Room".to_string());
        let screen = render(&mut app, 100, 14);
        assert!(screen.contains("Connecting to Living Room..."), "{screen}");
        app.search = crate::app::Search::Scanning;
        assert!(render(&mut app, 100, 14).contains("Searching for renderers..."));
    }

    #[test]
    fn the_bar_of_the_buffer_is_green_yellow_or_red() {
        for (held, colour) in [
            (3000, Color::Green),
            (1500, Color::Yellow),
            (500, Color::Red),
            (0, Color::Red),
        ] {
            let mut app = with_meters(35, status(held, 0));
            let cells = render_cells(&mut app, 100, 14);
            // the first cell of the bar: filled when anything is there, else the empty one
            let line = line_of(&cells, 3);
            let x = line.chars().position(|c| c == '█' || c == '░').unwrap();
            assert_eq!(cells[(x as u16, 3)].fg, colour, "held {held} ms");
        }
    }

    #[test]
    fn there_is_no_buffer_meter_when_there_is_no_buffer() {
        // a stream sent straight to the renderer has no buffer of ours
        let mut app = showing(TransportState::Playing);
        if let Some(p) = app.playing.as_mut() {
            p.volume = Some(35);
        }
        app.buffer = None;
        let screen = render(&mut app, 100, 14);
        assert!(!screen.contains("Buffer"));
        assert!(screen.contains("Volume"));
    }

    #[test]
    fn the_buffer_meter_is_left_out_when_it_would_run_into_the_text() {
        let mut app = with_meters(35, status(3000, 2000));
        // a screen too narrow for the state line and the meter side by side
        let screen = render(&mut app, 40, 14);
        assert!(!screen.contains("Buffer"));
        assert!(screen.contains("Playing"));
    }

    #[test]
    fn the_buffer_is_shown_while_the_station_is_still_loading() {
        // pressing Enter: the relay exists and its buffer is filling, before anything plays
        let mut app = starting("Jazz FM");
        app.buffer = Some(status(1000, 0));
        let cells = render_cells(&mut app, 100, 14);
        let state = line_of(&cells, 1);
        assert!(state.contains("Loading  Jazz FM"), "{state:?}");
        let line = line_of(&cells, 3);
        assert!(line.contains("Buffer ██░░░░░░░░  20%"), "{line:?}");
        // and it fills, as time goes by
        app.buffer = Some(status(4000, 0));
        let line = line_of(&render_cells(&mut app, 100, 14), 3);
        assert!(line.contains("Buffer ████████░░  80%"), "{line:?}");
    }

    #[test]
    fn a_station_that_goes_straight_to_the_renderer_shows_no_buffer_while_loading() {
        let mut app = starting("Jazz FM");
        app.buffer = None;
        let screen = render(&mut app, 100, 14);
        assert!(screen.contains("Loading  Jazz FM"));
        assert!(!screen.contains("Buffer"));
    }

    #[test]
    fn a_resumed_station_shows_the_buffer_too() {
        // the buffer is what matters most just after a resume
        let mut app = with_meters(35, status(2500, 1500));
        app.set_resuming();
        let line = line_of(&render_cells(&mut app, 100, 14), 3);
        assert!(line.contains("Buffer ████████░░  80%"), "{line:?}");
    }

    #[test]
    fn the_status_line_says_when_a_station_is_already_playing() {
        let mut app = showing(TransportState::Playing);
        app.notice = Some(crate::app::Notice::new(
            "Jazz FM is already playing".to_string(),
            false,
        ));
        let cells = render_cells(&mut app, 100, 14);
        // the status line is the one above the key hints
        let line = line_of(&cells, 12);
        assert!(line.contains("Jazz FM is already playing"), "{line:?}");
        // as information: green, not the red of an error
        assert_eq!(
            colour_of(&cells, "Jazz FM is already playing", 12),
            Some(Color::Green)
        );
    }

    /// The Quality and Stream lines of the top block: the text after each label.
    fn quality_and_stream(app: &mut App) -> (String, String) {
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

    #[test]
    fn the_quality_and_stream_labels_are_always_there() {
        let apps: Vec<(&str, App)> = vec![
            ("no renderer", {
                let mut app = app();
                app.search = crate::app::Search::Idle;
                app
            }),
            ("nothing read yet", {
                let mut app = app();
                app.renderers = vec![];
                app
            }),
            ("playing", showing(TransportState::Playing)),
            ("paused", showing(TransportState::Paused)),
            ("stopped", showing(TransportState::Stopped)),
            ("nothing loaded", showing(TransportState::NoMediaPresent)),
            ("loading", showing(TransportState::Transitioning)),
            ("starting", starting("Jazz FM")),
            ("playing with nothing known", {
                let mut app = app();
                app.playing = Some(Playing {
                    state: TransportState::Playing,
                    ..Playing::default()
                });
                app
            }),
        ];
        for (name, mut app) in apps {
            let cells = render_cells(&mut app, 100, 14);
            let quality = line_of(&cells, 2);
            let stream = line_of(&cells, 3);
            let track = line_of(&cells, 4);
            assert!(quality.starts_with("│   Quality"), "{name}: {quality:?}");
            assert!(stream.starts_with("│   Stream"), "{name}: {stream:?}");
            assert!(track.starts_with("│   Track"), "{name}: {track:?}");
            // the block is always as high as that
            assert!(line_of(&cells, 5).starts_with('└'), "{name}");
        }
    }

    #[test]
    fn what_is_known_is_filled_in_and_the_rest_stays_empty() {
        // nothing known: both empty
        let mut app = app();
        app.playing = Some(Playing {
            state: TransportState::Stopped,
            ..Playing::default()
        });
        assert_eq!(quality_and_stream(&mut app), (String::new(), String::new()));

        // only the stream known
        let mut app = app_with(Playing {
            state: TransportState::Playing,
            uri: Some("http://example.org/jazz".to_string()),
            ..Playing::default()
        });
        assert_eq!(
            quality_and_stream(&mut app),
            (String::new(), "http://example.org/jazz".to_string())
        );

        // only the quality known
        let mut app = app_with(Playing {
            state: TransportState::Playing,
            quality: Some("24-bit/96 kHz | ~320 kbps".to_string()),
            ..Playing::default()
        });
        assert_eq!(
            quality_and_stream(&mut app),
            ("24-bit/96 kHz | ~320 kbps".to_string(), String::new())
        );

        // both, and the container next to the quality
        let mut app = showing(TransportState::Playing);
        assert_eq!(
            quality_and_stream(&mut app),
            (
                "Ogg FLAC 24-bit/96 kHz | ~320 kbps".to_string(),
                "http://example.org/jazz".to_string()
            )
        );
    }

    fn app_with(playing: Playing) -> App {
        let mut app = app();
        app.playing = Some(playing);
        app
    }

    #[test]
    fn a_station_that_is_starting_shows_what_the_playlist_knows_about_it_except_the_address() {
        let mut app = app();
        app.list.stations[0].container = Some("Ogg FLAC".to_string());
        app.set_starting("Jazz FM");
        let (quality, stream) = quality_and_stream(&mut app);
        assert_eq!(quality, "Ogg FLAC 24-bit/96 kHz | ~320 kbps");
        assert_eq!(
            stream, "",
            "the station's own address is not shown while it starts"
        );
        // a station the playlist does not have: the labels, with nothing in them
        app.set_starting("Somewhere Else");
        assert_eq!(quality_and_stream(&mut app), (String::new(), String::new()));
    }

    #[test]
    fn the_block_keeps_its_height_in_every_state_so_the_list_does_not_jump() {
        for mut app in [
            app(),
            showing(TransportState::Playing),
            showing(TransportState::Paused),
            starting("Jazz FM"),
        ] {
            let cells = render_cells(&mut app, 100, 14);
            assert!(
                line_of(&cells, 6).contains("Stations"),
                "{}",
                line_of(&cells, 6)
            );
        }
    }

    fn a_song() -> streamer_core::stream::TrackInfo {
        streamer_core::stream::TrackInfo {
            artist: Some("Thompson Twins".to_string()),
            title: Some("Hold Me Now".to_string()),
            album: Some("Greatest Hits".to_string()),
            date: Some("1996".to_string()),
            genre: Some("Pop Rock".to_string()),
        }
    }

    /// The text after the Track label.
    fn track_line(app: &mut App) -> String {
        let line = line_of(&render_cells(app, 110, 14), 4);
        let at = line.find("Track").expect("the Track label");
        line[at + "Track".len()..]
            .trim_end_matches('│')
            .trim()
            .to_string()
    }

    #[test]
    fn the_song_is_shown_with_its_artist_and_what_else_the_station_says() {
        let mut app = showing(TransportState::Playing);
        app.track = Some(a_song());
        assert_eq!(
            track_line(&mut app),
            "Thompson Twins – Hold Me Now  Greatest Hits (1996) · Pop Rock"
        );
        // the song is in bold and the rest is dim, so that the song stands out
        let cells = render_cells(&mut app, 110, 14);
        let line = line_of(&cells, 4);
        let at = line.chars().position(|c| c == 'T').unwrap_or(0);
        let song_at = line
            .find("Thompson")
            .map(|b| line[..b].chars().count())
            .unwrap();
        let album_at = line
            .find("Greatest")
            .map(|b| line[..b].chars().count())
            .unwrap();
        assert!(
            cells[(song_at as u16, 4)]
                .modifier
                .contains(ratatui::style::Modifier::BOLD)
        );
        assert_eq!(cells[(album_at as u16, 4)].fg, Color::DarkGray);
        let _ = at;
    }

    #[test]
    fn a_station_that_puts_everything_in_the_title_is_shown_as_it_says() {
        let mut app = showing(TransportState::Playing);
        app.track = Some(streamer_core::stream::TrackInfo {
            title: Some("Three Days Grace - Break".to_string()),
            ..Default::default()
        });
        assert_eq!(track_line(&mut app), "Three Days Grace - Break");
    }

    #[test]
    fn the_song_that_a_renderer_reports_is_shown_when_the_relay_has_none() {
        // a stream that goes straight to the renderer: the renderer read the song itself
        let mut app = showing(TransportState::Playing);
        if let Some(p) = app.playing.as_mut() {
            p.track = Some(a_song());
        }
        app.track = None;
        assert!(track_line(&mut app).starts_with("Thompson Twins – Hold Me Now"));
        // and when both have one, the relay's, which is timed with the audio, is the one
        app.track = Some(streamer_core::stream::TrackInfo {
            artist: Some("Someone Else".to_string()),
            title: Some("Another Song".to_string()),
            ..Default::default()
        });
        assert!(track_line(&mut app).starts_with("Someone Else – Another Song"));
    }

    #[test]
    fn the_track_label_is_always_there_and_the_song_only_when_there_is_one() {
        let mut app = showing(TransportState::Playing);
        app.track = None;
        assert_eq!(track_line(&mut app), "");
        // an empty song is no song
        app.track = Some(streamer_core::stream::TrackInfo::default());
        assert_eq!(track_line(&mut app), "");
        // nothing but the album: no headline, the details alone
        app.track = Some(streamer_core::stream::TrackInfo {
            album: Some("Only An Album".to_string()),
            ..Default::default()
        });
        assert_eq!(track_line(&mut app), "Only An Album");
    }

    #[test]
    fn a_station_that_sends_empty_tags_as_quotation_marks_shows_a_blank_track_line() {
        // as the relay reads them: ARTIST="" and TITLE=""
        let comments = vec![
            ("artist".to_string(), "\"\"".to_string()),
            ("title".to_string(), "\"\"".to_string()),
            ("album".to_string(), "\"\"".to_string()),
        ];
        let mut app = showing(TransportState::Playing);
        app.track = Some(streamer_core::stream::TrackInfo::from_comments(&comments));
        assert_eq!(track_line(&mut app), "");
        assert!(
            !render(&mut app, 110, 14).contains("\"\""),
            "no bare quotation marks"
        );
    }

    /// An app that plays Jazz FM through the stream of this program.
    async fn streamed() -> App {
        let mut app = showing(TransportState::Playing);
        let live = std::sync::Arc::new(streamer_core::stream::live::Live::detached(
            streamer_core::stream::live::LiveConfig::new(
                streamer_core::stream::pcm::OutputFormat::HI_RES,
                std::time::Duration::from_secs(5),
            ),
        ));
        app.session = Some(std::sync::Arc::new(
            streamer_core::session::PcmSession::detached(live).await,
        ));
        if let Some(p) = app.playing.as_mut() {
            // the renderer reports the address of the stream, whatever is heard
            p.uri = Some("http://192.168.0.121:49173/stream.wav?start=3".to_string());
            p.station_url = Some("http://example.org/jazz".to_string());
        }
        app
    }

    #[tokio::test]
    async fn a_station_through_this_computer_shows_its_own_address_and_what_is_sent() {
        let mut app = streamed().await;
        let (quality, stream) = quality_and_stream(&mut app);
        assert_eq!(
            stream, "http://example.org/jazz",
            "never the address of the stream"
        );
        assert!(
            quality.contains("⮕  PCM 24-bit/192 kHz | 9216 kbps"),
            "{quality:?}"
        );
        let screen = render(&mut app, 110, 14);
        assert!(
            !screen.contains("stream.wav") && !screen.contains("?start"),
            "{screen}"
        );
    }

    #[tokio::test]
    async fn while_a_station_starts_the_stream_is_blank() {
        let mut app = streamed().await;
        app.set_starting("Jazz FM");
        assert_eq!(quality_and_stream(&mut app).1, "");
    }

    /// A station that loads behind the playing one, at this buffer fill.
    fn loading_behind(app: &mut App, held_ms: u64) {
        app.set_incoming(crate::app::Incoming {
            name: "Rock FM".to_string(),
            live: None,
            buffer: Some(status(held_ms, 0)),
        });
    }

    /// The same, once the stream has gone over and the station is heard in `wait`.
    fn handed_over(app: &mut App, wait: std::time::Duration) {
        loading_behind(app, 5000);
        app.set_handover_in(wait);
    }

    /// The top block's bottom border: a corner, dashes, a corner.
    fn assert_plain_border(line: &str) {
        let inside: String = line
            .chars()
            .skip(1)
            .take(line.chars().count() - 2)
            .collect();
        assert!(
            line.starts_with('└') && line.ends_with('┘') && inside.chars().all(|c| c == '─'),
            "{line:?}"
        );
    }

    /// Everything of the screen but the contents of the rows that change: the number of rows and
    /// where each border is.
    fn borders_of(cells: &ratatui::buffer::Buffer) -> Vec<usize> {
        lines_of(cells)
            .iter()
            .enumerate()
            .filter(|(_, l)| l.starts_with(['┌', '└']))
            .map(|(y, _)| y)
            .collect()
    }

    #[tokio::test]
    async fn a_station_that_loads_is_a_meter_under_the_buffer_meter() {
        let mut app = with_meters(50, status(5000, 0));
        loading_behind(&mut app, 3500);
        let cells = render_cells(&mut app, 120, 14);
        assert_plain_border(&line_of(&cells, 5));
        // the row under the Buffer meter ends with the meter, with the cells and the value in
        // the columns of the Buffer meter
        let buffer = line_of(&cells, 3);
        let next = line_of(&cells, 4);
        assert!(
            next.trim_end_matches('│')
                .ends_with("Next Rock FM ███████░░░  70% "),
            "{next:?}"
        );
        assert_eq!(column_of(&next, "█"), column_of(&buffer, "█"));
        assert_eq!(column_of(&next, "%"), column_of(&buffer, "%"));
        // the right ends of the names line up
        let end = |line: &str, name: &str| column_of(line, name) + name.chars().count();
        assert_eq!(end(&next, "Rock FM"), end(&buffer, "Buffer"));
        assert_eq!(end(&next, "Rock FM"), end(&line_of(&cells, 2), "Volume"));
        // the key line offers Esc, and moves nothing
        let keys = line_of(&cells, 13);
        assert!(keys.starts_with("    Esc :Cancel  Enter :Play"), "{keys:?}");
        assert_eq!(
            keys.trim_end().chars().count(),
            "    Esc :Cancel  Enter :Play  p :Pause  s :Stop  +/- :Volume  h :Help  q :Quit"
                .chars()
                .count()
        );
        // the rows of the station that plays are where they were
        assert!(line_of(&cells, 1).contains("Jazz FM"));
        assert!(buffer.contains("Buffer ██████████ 100%"), "{buffer:?}");
        // without a station behind it the row is the Track row alone
        app.clear_playback();
        let cells = render_cells(&mut app, 120, 14);
        assert!(!line_of(&cells, 4).contains("Next"));
        assert!(!line_of(&cells, 13).contains("Esc"));
    }

    #[tokio::test]
    async fn once_handed_over_the_meter_is_full_with_the_seconds_on_two_blocks() {
        let mut app = with_meters(50, status(5000, 0));
        handed_over(&mut app, std::time::Duration::from_millis(7_600));
        let cells = render_cells(&mut app, 120, 14);
        assert_plain_border(&line_of(&cells, 5));
        let (buffer, next) = (line_of(&cells, 3), line_of(&cells, 4));
        assert!(
            next.trim_end_matches('│')
                .ends_with("Next Rock FM ████8s████ 100% "),
            "{next:?}"
        );
        // the blocks are in the columns of the Buffer meter's, the seconds on the middle two
        let first = column_of(&buffer, "█");
        assert_eq!(column_of(&next, "█"), first);
        assert_eq!(column_of(&next, "8s"), first + 4);
        let end = |line: &str, name: &str| column_of(line, name) + name.chars().count();
        assert_eq!(end(&next, "Rock FM"), end(&buffer, "Buffer"));
        // black letters on the colour of the bar
        let y = 4;
        for x in [first + 4, first + 5] {
            let cell = &cells[(u16::try_from(x).unwrap(), y)];
            assert_eq!(cell.fg, Color::Black);
            assert_eq!(cell.bg, Color::Green);
        }
        assert_eq!(
            cells[(u16::try_from(first + 3).unwrap(), y)].fg,
            Color::Green
        );
        assert!(!line_of(&cells, 13).contains("Esc"));
    }

    #[tokio::test]
    async fn nothing_changes_when_nothing_loads() {
        let mut app = with_meters(50, status(5000, 0));
        let cells = render_cells(&mut app, 120, 14);
        assert_plain_border(&line_of(&cells, 5));
        let track = line_of(&cells, 4);
        assert!(!track.contains("Next") && !track.contains("Plays"));
        assert!(
            line_of(&cells, 13)
                .trim_end()
                .ends_with("p :Pause  s :Stop  +/- :Volume  h :Help  q :Quit")
        );
        assert!(line_of(&cells, 13).starts_with("    Enter :Play"));
    }

    #[tokio::test]
    async fn the_screen_does_not_change_height_when_a_station_loads() {
        let mut app = with_meters(50, status(5000, 0));
        let without = borders_of(&render_cells(&mut app, 120, 14));
        loading_behind(&mut app, 3500);
        assert_eq!(borders_of(&render_cells(&mut app, 120, 14)), without);
        handed_over(&mut app, std::time::Duration::from_secs(3));
        assert_eq!(borders_of(&render_cells(&mut app, 120, 14)), without);
    }

    #[tokio::test]
    async fn a_long_track_gives_way_to_the_meter() {
        use streamer_core::stream::TrackInfo;
        let mut app = with_meters(50, status(5000, 0));
        app.track = Some(TrackInfo {
            artist: Some("An Artist With A Very Long Name".to_string()),
            title: Some("A Song Whose Title Goes On And On And On For Quite Some Time".to_string()),
            album: Some("An Album".to_string()),
            ..TrackInfo::default()
        });
        loading_behind(&mut app, 3500);
        let cells = render_cells(&mut app, 100, 14);
        let row = line_of(&cells, 4);
        let dots = row.find('…').expect(&row);
        let next = row.find("Next").unwrap();
        assert!(
            row[..next].trim_end().ends_with('…')
                && row[..dots].chars().count() + 2 < column_of(&row, "Next"),
            "{row:?}"
        );
        // without the station behind it, the whole track is back
        app.clear_playback();
        let row = line_of(&render_cells(&mut app, 100, 14), 4);
        assert!(row.contains("An Album") || !row.contains('…'), "{row:?}");
    }

    #[tokio::test]
    async fn the_volume_stays_on_the_quality_row_and_the_text_gives_way() {
        let mut app = streamed().await;
        if let Some(p) = app.playing.as_mut() {
            p.quality = Some("24-bit/192 kHz | ~3790 kbps".to_string());
            p.container = Some("Ogg FLAC".to_string());
            p.volume = Some(35);
            p.muted = Some(false);
        }
        let cells = render_cells(&mut app, 80, 14);
        let lines = lines_of(&cells);
        assert!(lines[2].contains("Volume ████░░░░░░   35"), "{}", lines[2]);
        let title = "┌── Searching for renderers... ";
        assert!(lines[0].starts_with(title), "{}", lines[0]);
        let rest: String = lines[0].chars().skip(title.chars().count()).collect();
        assert!(
            rest.ends_with('┐') && rest.trim_end_matches('┐').chars().all(|c| c == '─'),
            "{}",
            lines[0]
        );
        assert!(!lines.join("\n").contains('⮕'));
        // nothing runs into the meter
        let volume = column_of(&lines[2], "Volume");
        let text: String = lines[2].chars().take(volume).collect();
        assert!(
            text.trim_end().chars().count() + 2 <= volume,
            "{}",
            lines[2]
        );

        // and with room, the output is there
        let cells = render_cells(&mut app, 140, 14);
        assert!(line_of(&cells, 2).contains("⮕"));
    }

    #[test]
    fn the_buffer_of_the_station_that_loads_has_the_colours_of_a_buffer() {
        let mut app = with_meters(50, status(5000, 0));
        for (held, colour) in [
            (500, Color::Red),
            (2500, Color::Yellow),
            (4900, Color::Green),
        ] {
            app.set_incoming(crate::app::Incoming {
                name: "Rock FM".to_string(),
                live: None,
                buffer: Some(status(held, 0)),
            });
            let cells = render_cells(&mut app, 110, 14);
            assert_eq!(colour_of(&cells, "█", 4), Some(colour), "{held} ms");
        }
    }

    #[test]
    fn a_stream_that_goes_straight_to_the_renderer_shows_the_address_of_the_station() {
        // no relay: the renderer plays the station's own address, and that is the stream
        let mut app = showing(TransportState::Playing);
        if let Some(p) = app.playing.as_mut() {
            p.uri = Some("http://example.org/jazz?token=abc".to_string());
        }
        assert_eq!(
            quality_and_stream(&mut app).1,
            "http://example.org/jazz?token=abc",
            "its own query is part of it"
        );
    }

    #[test]
    fn the_song_of_the_old_station_is_not_shown_while_a_new_one_starts() {
        let mut app = showing(TransportState::Playing);
        app.track = Some(a_song());
        app.set_starting("Rock FM");
        assert_eq!(track_line(&mut app), "");
        assert!(!render(&mut app, 110, 14).contains("Hold Me Now"));
    }

    #[test]
    fn a_very_long_song_does_not_break_the_screen() {
        let mut app = showing(TransportState::Playing);
        app.track = Some(streamer_core::stream::TrackInfo {
            artist: Some("A".repeat(300)),
            title: Some("T".repeat(300)),
            ..Default::default()
        });
        let cells = render_cells(&mut app, 80, 14);
        // it is cut at the border, and the border is whole
        assert!(line_of(&cells, 4).ends_with('│'));
        assert!(line_of(&cells, 6).contains("Stations"));
    }

    #[test]
    fn the_list_says_which_stations_name_their_songs() {
        let mut app = app();
        app.list.stations[0].track_info = Some("yes".to_string());
        app.list.stations[1].track_info = Some("no".to_string());
        let screen = render(&mut app, 110, 14);
        let jazz = screen.lines().find(|l| l.contains("Jazz FM")).unwrap();
        let rock = screen.lines().find(|l| l.contains("Rock FM")).unwrap();
        assert!(jazz.contains("Track Info"), "{jazz}");
        assert!(
            !rock.contains("Track Info") && rock.contains(" - "),
            "{rock}"
        );
        // not the old words
        assert!(!screen.contains("tags"));
    }

    /// The column where `text` starts on the line, in characters.
    fn column(line: &str, text: &str) -> Option<usize> {
        line.find(text).map(|b| line[..b].chars().count())
    }

    #[test]
    fn the_dash_is_in_the_middle_of_the_column() {
        // a column as wide as "Track Info" (10): the dash is the 5th of 10 cells
        let mut app = app();
        app.list.stations[0].track_info = Some("yes".to_string());
        app.list.stations[1].track_info = Some("no".to_string());
        let screen = render(&mut app, 110, 14);
        let jazz = screen.lines().find(|l| l.contains("Jazz FM")).unwrap();
        let rock = screen.lines().find(|l| l.contains("Rock FM")).unwrap();
        let start = column(jazz, "Track Info").unwrap();
        // the dash: the first one after the name, in the column of the first row
        let dash = rock.chars().skip(start).position(|c| c == '-').unwrap();
        assert_eq!(dash, 4, "centred in 10 cells: {rock:?}");
    }

    #[test]
    fn the_columns_are_song_information_then_the_container_then_the_quality_then_the_bitrate() {
        let mut app = app();
        app.list.stations[0].track_info = Some("yes".to_string());
        app.list.stations[0].container = Some("Ogg FLAC".to_string());
        let screen = render(&mut app, 120, 14);
        let jazz = screen.lines().find(|l| l.contains("Jazz FM")).unwrap();
        let track = column(jazz, "Track Info").unwrap();
        let container = column(jazz, "Ogg FLAC").unwrap();
        let quality = column(jazz, "24-bit/96 kHz").unwrap();
        let bitrate = column(jazz, "~320 kbps").unwrap();
        assert!(
            track < container && container < quality && quality < bitrate,
            "{jazz}"
        );
    }

    #[test]
    fn the_column_is_one_cell_wide_when_no_station_has_song_information() {
        // only dashes: the column is as wide as a dash
        let mut app = app();
        app.list.stations[0].track_info = Some("no".to_string());
        app.list.stations[1].track_info = Some("no".to_string());
        let screen = render(&mut app, 110, 14);
        assert!(!screen.contains("Track Info"));
        let jazz = screen.lines().find(|l| l.contains("Jazz FM")).unwrap();
        assert!(jazz.contains(" - "), "{jazz}");
    }

    #[test]
    fn a_station_that_was_not_checked_has_a_blank_where_the_others_have_a_dash() {
        let mut app = app();
        app.list.stations[0].track_info = Some("yes".to_string());
        // the second station: not checked
        let screen = render(&mut app, 110, 14);
        let rock = screen.lines().find(|l| l.contains("Rock FM")).unwrap();
        assert!(
            !rock.contains("Track Info") && !rock.contains(" - "),
            "{rock}"
        );
    }

    #[test]
    fn a_station_that_was_not_checked_says_nothing_about_songs() {
        let mut app = app();
        let screen = render(&mut app, 110, 14);
        assert!(!screen.contains("Track Info"));
    }

    #[test]
    fn the_columns_stay_aligned_with_and_without_the_song_column() {
        let mut app = app();
        app.list.stations[0].track_info = Some("yes".to_string());
        app.list.stations[0].container = Some("Ogg FLAC".to_string());
        app.list.stations[1].container = Some("Ogg FLAC".to_string());
        let screen = render(&mut app, 110, 14);
        let jazz = screen.lines().find(|l| l.contains("Jazz FM")).unwrap();
        let rock = screen.lines().find(|l| l.contains("Rock FM")).unwrap();
        let column = |line: &str, text: &str| line.find(text).map(|b| line[..b].chars().count());
        // the container is at the same place in both rows, whether or not the row has the song column
        assert_eq!(column(jazz, "Ogg FLAC"), column(rock, "Ogg FLAC"));
    }

    #[test]
    fn a_tiny_terminal_does_not_panic() {
        let _ = render(&mut app(), 10, 3);
        let _ = render(&mut app(), 1, 1);
    }

    /// The column (in characters) where `text` first appears in `line`.
    fn column_of(line: &str, text: &str) -> usize {
        let byte = line
            .find(text)
            .unwrap_or_else(|| panic!("{text:?} not in {line:?}"));
        line[..byte].chars().count()
    }

    /// The column of the last character inside the right border of `line` that is not blank.
    fn last_column(line: &str) -> usize {
        let inside: String = line.chars().take(line.chars().count() - 1).collect();
        inside.trim_end().chars().count() - 1
    }

    #[tokio::test]
    async fn the_screen_sits_on_one_column_grid() {
        use streamer_core::stream::TrackInfo;
        let stations: Vec<Station> = (1..=120)
            .map(|n| Station {
                name: format!("Station {n}"),
                url: format!("http://example.org/{n}"),
                description: Some("16-bit/44.1 kHz | ~128 kbps".to_string()),
                container: Some("MP3".to_string()),
                track_info: Some("yes".to_string()),
                ..Station::default()
            })
            .collect();
        let mut app = App::new(stations, None);
        app.list.selected = 104;
        let mut playing = playing_jazz();
        playing.quality = Some("24-bit/96 kHz | ~320 kbps".to_string());
        playing.volume = Some(50);
        playing.muted = Some(false);
        app.playing = Some(playing);
        app.track = Some(TrackInfo {
            artist: Some("Thompson Twins".to_string()),
            title: Some("Hold Me Now".to_string()),
            ..TrackInfo::default()
        });
        app.buffer = Some(status(2500, 0));
        app.set_incoming(crate::app::Incoming {
            name: "Radio Club 80 | Retro".to_string(),
            live: None,
            buffer: Some(status(2500, 0)),
        });
        let cells = render_cells(&mut app, 120, 14);
        let line = |y| line_of(&cells, y);
        let (l, v) = (LABEL_COLUMN, VALUE_COLUMN);
        assert_eq!((l, v), (4, 13));

        // box titles start at the label column, after two border characters
        assert_eq!(column_of(&line(0), "Searching"), l, "{}", line(0));
        assert!(line(0).starts_with("┌── "));
        let list_top = (6..14).find(|y| line(*y).contains("Stations")).unwrap();
        assert_eq!(column_of(&line(list_top), "Stations"), l);
        assert!(line(list_top).starts_with("┌── "));

        // labels at L, values at V
        for (y, label) in [(1, "Playing"), (2, "Quality"), (3, "Stream"), (4, "Track")] {
            assert_eq!(column_of(&line(y), label), l, "{}", line(y));
        }
        assert_eq!(column_of(&line(1), "Jazz FM"), v, "{}", line(1));
        assert_eq!(column_of(&line(2), "24-bit"), v);
        assert_eq!(column_of(&line(3), "http://"), v);
        assert_eq!(column_of(&line(4), "Thompson"), v);

        // the station behind the playing one is a meter on the Track row; the border is plain
        assert!(
            line(4).contains("Next Radio Club 80 | Retro"),
            "{}",
            line(4)
        );
        assert!(
            line(5).starts_with("└──") && !line(5).contains("Next"),
            "{}",
            line(5)
        );

        // the list: cursor in the spinner column, number at L, names at V
        let row = (list_top + 1..14)
            .find(|y| line(*y).contains("Station 105"))
            .expect("the selected station is on screen");
        let row_text = line(row);
        assert_eq!(column_of(&row_text, "›"), 2, "{row_text}");
        assert_eq!(column_of(&row_text, "105"), l, "{row_text}");
        assert_eq!(column_of(&row_text, "Station 105"), v, "{row_text}");

        // everything on the right ends in the same column: the meters and the bitrate column
        let volume_end = last_column(&line(2));
        assert_eq!(last_column(&line(3)), volume_end, "{}", line(3));
        assert_eq!(last_column(&row_text), volume_end, "{row_text}");
        assert_eq!(volume_end, 120 - 3);

        // the lines under the list are indented to L, the address under the Stream value
        let under = line(11);
        assert_eq!(column_of(&under, "Stream"), l, "{under}");
        assert_eq!(column_of(&under, "http://"), v, "{under}");
        assert_eq!(column_of(&line(13), "Esc"), l, "{}", line(13));
    }

    #[test]
    fn the_key_line_is_short_and_fits_80_columns() {
        let short = "Enter :Play  p :Pause  s :Stop  +/- :Volume  h :Help  q :Quit";
        for width in [120, 80] {
            let mut app = app();
            app.playing = Some(playing_jazz());
            let line = line_of(&render_cells(&mut app, width, 14), 13);
            assert_eq!(line.trim_end(), format!("    {short}"), "{width}");
        }
        let mut app = app();
        let mut paused = playing_jazz();
        paused.state = TransportState::Paused;
        app.playing = Some(paused);
        let line = line_of(&render_cells(&mut app, 80, 14), 13);
        assert!(
            line.contains("p :Resume") && !line.contains("p :Pause"),
            "{line:?}"
        );
    }

    fn lines_of(cells: &ratatui::buffer::Buffer) -> Vec<String> {
        (0..cells.area.height).map(|y| line_of(cells, y)).collect()
    }

    const HELP_KEYS: [&str; 17] = [
        "Playback",
        "Stations",
        "Renderer",
        "Enter",
        "Pause / Resume",
        "Stop",
        "+/-",
        "Mute",
        "↑/↓",
        "g/G",
        "Home/End",
        "/",
        "Check station",
        "Check all",
        "Choose device",
        "Search again",
        "Close this help",
    ];

    #[test]
    fn the_help_box_has_three_groups_side_by_side() {
        let mut app = app();
        app.overlay = crate::app::Overlay::Help;
        let cells = render_cells(&mut app, 120, 24);
        let lines = lines_of(&cells);
        let text = lines.join("\n");
        for key in HELP_KEYS {
            assert!(text.contains(key), "{key} in\n{text}");
        }
        let top = lines.iter().position(|l| l.contains("Keys")).unwrap();
        // 80 wide and 13 high, in the middle
        let left = column_of(&lines[top], "┌");
        assert_eq!(left, (120 - 80) / 2);
        assert_eq!(column_of(&lines[top], "Keys"), left + 4, "{}", lines[top]);
        assert!(lines[top].contains("┌── Keys ──"));
        let bottom = (top + 1..24).find(|y| lines[*y].contains('└')).unwrap();
        assert_eq!(bottom - top + 1, 13);
        let lines: Vec<String> = lines[top..=bottom].to_vec();
        // the three headings share a row, the content starts three columns in
        let heading = lines.iter().find(|l| l.contains("Playback")).unwrap();
        assert!(heading.contains("Stations") && heading.contains("Renderer"));
        assert_eq!(column_of(heading, "Playback"), left + 3);
        assert_eq!(column_of(heading, "Stations"), left + 3 + 25);
        assert_eq!(column_of(heading, "Renderer"), left + 3 + 50);
        let row = lines.iter().find(|l| l.contains("Enter")).unwrap();
        assert_eq!(column_of(row, "Enter"), left + 3);
        assert_eq!(column_of(row, "Play"), left + 3 + LABEL_WIDTH);
        // the last row
        let last = lines
            .iter()
            .find(|l| l.contains("Close this help"))
            .unwrap();
        assert!(last.contains("q") && last.contains("Quit") && last.contains("h ? Esc"));
    }

    #[test]
    fn the_help_box_fits_80_columns_and_stacks_on_a_narrow_screen() {
        let mut app = app();
        app.overlay = crate::app::Overlay::Help;
        let wide = lines_of(&render_cells(&mut app, 80, 24));
        let heading = wide.iter().find(|l| l.contains("Playback")).unwrap();
        assert!(heading.contains("Renderer"), "{heading}");

        let cells = render_cells(&mut app, 60, 40);
        let lines = lines_of(&cells);
        let text = lines.join("\n");
        for key in HELP_KEYS {
            assert!(text.contains(key), "{key} in\n{text}");
        }
        // stacked: the headings are on rows of their own, and the box is narrower than the screen
        let top = lines.iter().position(|l| l.contains("Keys")).unwrap();
        let rows: Vec<usize> = ["Playback", "Stations", "Renderer"]
            .iter()
            .map(|h| top + lines[top..].iter().position(|l| l.contains(h)).unwrap())
            .collect();
        assert!(rows[0] < rows[1] && rows[1] < rows[2]);
        let left = column_of(&lines[top], "┌── Keys");
        let right = lines[top].chars().position(|c| c == '┐').unwrap();
        assert!(right - left + 1 < 60);
        // every row of the box is closed on the right, in the same column
        let bottom = (top + 1..40).find(|y| lines[*y].contains('└')).unwrap();
        for line in &lines[top..=bottom] {
            let cells: Vec<char> = line.chars().collect();
            assert!(['┌', '│', '└'].contains(&cells[left]), "{line:?}");
            assert!(['┐', '│', '┘'].contains(&cells[right]), "{line:?}");
        }
    }

    #[test]
    fn a_short_screen_keeps_the_last_row_of_the_help_box() {
        let mut app = app();
        app.overlay = crate::app::Overlay::Help;
        let lines = lines_of(&render_cells(&mut app, 60, 12));
        let text = lines.join("\n");
        assert!(
            text.contains("Close this help") && text.contains("Quit"),
            "{text}"
        );
        assert!(text.contains("Playback"));
    }
}
