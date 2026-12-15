use super::*;

/// Columns between the left border of the top block and its text: blank, then a column that
/// holds the spinner while a station loads, then blank.
pub(super) const HEADER_PADDING: u16 = 3;

/// The top block is never lower than this: a state line, the quality, the stream and the song,
/// in a frame.
pub(super) const HEADER_MIN_HEIGHT: u16 = 6;

/// The width of the labels (`Quality`, `Stream`) in front of the values of the top block.
pub(super) const LABEL_WIDTH: usize = 9;

/// The column grid of the screen (0 is the left border): labels, titles and numbers start at
/// `LABEL_COLUMN`, values at `VALUE_COLUMN`.
pub(super) const LABEL_COLUMN: usize = 1 + HEADER_PADDING as usize;

pub(super) const VALUE_COLUMN: usize = LABEL_COLUMN + LABEL_WIDTH;

/// The title of a box: two border characters in front, so that the text starts at the label
/// column.
pub(super) fn box_title(text: String) -> Line<'static> {
    Line::from(vec![Span::raw("\u{2500}\u{2500}"), Span::raw(text)])
}

/// `word` as a cell of the label width, so that what follows starts at the value column; a word
/// that is longer keeps two spaces after it.
pub(super) fn word_cell(word: &str) -> String {
    let width = word.chars().count();
    if width < LABEL_WIDTH {
        format!("{word:<LABEL_WIDTH$}")
    } else {
        format!("{word}  ")
    }
}

/// How much of the width of the screen the text of the top block can use.
pub(super) fn header_text_width(screen_width: u16) -> usize {
    usize::from(screen_width.saturating_sub(2 + HEADER_PADDING)).max(1)
}

/// The height of the top block: its lines, which depend on how many the stream URL needs, and
/// the frame around them.
pub(super) fn header_height(app: &App, screen_width: u16) -> u16 {
    let rows = now_playing_lines(app, header_text_width(screen_width), true).len();
    u16::try_from(rows)
        .unwrap_or(u16::MAX)
        .saturating_add(2)
        .max(HEADER_MIN_HEIGHT)
}

/// The lines of the top block. A stream URL that does not fit is cut into pieces under each
/// other, with the label only on the first, so that it can be read in full.
pub(super) fn now_playing_lines(app: &App, width: usize, with_output: bool) -> Vec<Line<'static>> {
    // The block always has the same three lines: what is going on, and the Quality and the Stream
    // with their labels. What is known about them is filled in; the rest stays empty.
    let (first, quality, container, stream) = state_parts(app);
    let mut lines = vec![Line::from(first)];
    lines.push(quality_line(app, quality, container, with_output));
    lines.extend(stream_lines(stream, width));
    lines.push(track_line(app));
    lines
}

const DIM: Style = Style::new().fg(Color::DarkGray);
const YELLOW: Style = Style::new().fg(Color::Yellow);

fn label(name: &str) -> Span<'static> {
    Span::styled(format!("{name:<LABEL_WIDTH$}"), DIM)
}

fn margin() -> Span<'static> {
    Span::raw(" ".repeat(usize::from(HEADER_PADDING)))
}

/// The state word of the first line with the spinner in the middle one of the three columns:
/// blank, spinner, blank.
fn spinning(app: &App, word: &str) -> Vec<Span<'static>> {
    let frames = app.glyphs.spinner;
    vec![
        Span::raw(" "),
        Span::styled(frames[app.spinner_frame % frames.len()], YELLOW),
        Span::raw(" "),
        Span::styled(word_cell(word), YELLOW),
    ]
}

/// The first line, and what is known about the quality, the container and the stream.
#[allow(clippy::type_complexity)]
fn state_parts(
    app: &App,
) -> (
    Vec<Span<'static>>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    if let Some(name) = app.player.starting_name() {
        // a station was just asked for: the old state is not shown, but what the playlist says
        // about this station is
        let mut line = spinning(app, "Loading");
        line.push(Span::styled(
            name.to_string(),
            Style::new().add_modifier(Modifier::BOLD),
        ));
        let station = app.player.stations().iter().find(|s| s.name == name);
        let quality = station
            .map(|s| s.quality().to_string())
            .filter(|q| !q.is_empty());
        // The address of the station is not shown: a stream that has to be converted is not
        // played from there, the renderer is given the relay's address instead, and showing one
        // and then the other is only a distraction. The stream shows when the renderer has it.
        return (
            line,
            quality,
            station.and_then(|s| s.container.clone()),
            None,
        );
    }
    let Some(p) = &app.player.playing() else {
        let text = if app.player.active_renderer().is_some() {
            "Reading the state of the renderer..."
        } else {
            "Press d to choose a renderer."
        };
        return (vec![margin(), Span::raw(text)], None, None, None);
    };
    // the state is a coloured word, with no symbol
    let state = state_word(&p.state).unwrap_or(p.state.as_str());
    let color = match p.state {
        TransportState::Playing => Color::Green,
        TransportState::Paused | TransportState::Transitioning => Color::Yellow,
        TransportState::Stopped => Color::Red,
        TransportState::NoMediaPresent => Color::DarkGray,
        _ => Color::Reset,
    };
    // a resume, or a load that the renderer reports, shows the spinner next to the state
    // while the station and its details stay where they are
    let mut line = if app.player.is_resuming() {
        spinning(app, "Resuming")
    } else if p.state.is_transitioning() {
        spinning(app, "Loading")
    } else {
        vec![
            margin(),
            Span::styled(word_cell(state), Style::new().fg(color)),
        ]
    };
    if let Some(title) = &p.title {
        // the name of the stream that is playing is green too
        let title_style = if p.state.is_playing() {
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
        line.push(Span::styled(time, DIM));
    }
    // the address of the stream the renderer gets never changes and says nothing: the
    // station's own address is what the Stream row shows
    let stream = if app.player.session().is_some() {
        p.station_url.clone()
    } else {
        p.uri.clone()
    };
    (
        line,
        p.quality.as_ref().map(|q| q.to_string()),
        p.container.clone(),
        stream,
    )
}

/// Quality: the format, what the stream is, and whether it goes through this computer.
fn quality_line(
    app: &App,
    quality: Option<String>,
    container: Option<String>,
    with_output: bool,
) -> Line<'static> {
    let mut spans = vec![margin(), label("Quality")];
    // what the station is, then what is sent: both start with the name of the format
    let has_container = container.is_some();
    if let Some(container) = container {
        spans.push(Span::styled(container, DIM));
    }
    if let Some(quality) = quality {
        let gap = if has_container { " " } else { "" };
        spans.push(Span::raw(format!("{gap}{quality}")));
    }
    if let Some(session) = &app.player.session()
        && app.player.starting_name().is_none()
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
            YELLOW,
        ));
    }
    Line::from(spans)
}

/// Stream: the address, cut into pieces under each other when it does not fit.
fn stream_lines(stream: Option<String>, width: usize) -> Vec<Line<'static>> {
    let characters: Vec<char> = stream.unwrap_or_default().chars().collect();
    if characters.is_empty() {
        return vec![Line::from(vec![margin(), label("Stream")])];
    }
    let room = width.saturating_sub(LABEL_WIDTH).max(1);
    characters
        .chunks(room)
        .enumerate()
        .map(|(n, piece)| {
            let start = if n == 0 {
                label("Stream")
            } else {
                Span::raw(" ".repeat(LABEL_WIDTH))
            };
            Line::from(vec![
                margin(),
                start,
                Span::raw(piece.iter().collect::<String>()),
            ])
        })
        .collect()
}

/// Track: the song that is heard, and what else the station says about it. While a station
/// starts, the song of the old one is not shown.
fn track_line(app: &App) -> Line<'static> {
    let mut spans = vec![margin(), label("Track")];
    let track = app
        .player
        .current_track()
        .filter(|_| app.player.starting_name().is_none());
    if let Some(track) = track {
        if let Some(headline) = track.headline() {
            spans.push(Span::styled(
                headline,
                Style::new().add_modifier(Modifier::BOLD),
            ));
        }
        if let Some(details) = track.details() {
            spans.push(Span::styled(format!("  {details}"), DIM));
        }
    }
    Line::from(spans)
}

/// The rows of the top block that hold the Quality and the Stream lines.
pub(super) const QUALITY_ROW: usize = 1;

pub(super) const STREAM_ROW: usize = 2;

/// `line` cut to `max` columns, ending in `…` when something was cut; the styles stay.
pub(super) fn cut_line(line: Line<'static>, max: usize) -> Line<'static> {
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
pub(super) const NEXT_NAME_WIDTH: usize = 24;

/// The meter of the station that loads behind the one that plays, as a line and its width: the
/// label ` Next <name> `, then the cells and the value of a meter, or, once the stream has gone
/// over, when the station is heard.
pub(super) fn next_meter(
    app: &App,
    incoming: &streamer_core::player::Incoming,
) -> (Line<'static>, usize) {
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
    match app.player.plays_in() {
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

pub(super) fn draw_now_playing(frame: &mut Frame, app: &App, area: Rect) {
    let title = match app.player.active_renderer() {
        Some(r) => match r.place() {
            Some(place) => format!(" {} ({place}) ", r.name),
            None => format!(" {} ", r.name),
        },
        None => match &app.player.search() {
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
    if let Some(status) = &app.player.buffer() {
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
    if let Some(volume) = app.player.playing().and_then(|p| p.volume) {
        let muted = app.player.playing().and_then(|p| p.muted) == Some(true);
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
    if let Some(incoming) = app.player.incoming() {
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
pub(super) fn state_word(state: &TransportState) -> Option<&'static str> {
    match state {
        TransportState::Playing => Some("Playing"),
        TransportState::Paused | TransportState::PausedRecording => Some("Paused"),
        TransportState::Stopped => Some("Stopped"),
        TransportState::Transitioning => Some("Loading"),
        TransportState::NoMediaPresent => Some("Nothing loaded"),
        TransportState::Other(_) | TransportState::Unknown => None,
    }
}
