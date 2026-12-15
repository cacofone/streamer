use super::*;

pub(super) fn draw_stations(frame: &mut Frame, app: &mut App, area: Rect) {
    let visible = app.visible();
    let selected = (!visible.is_empty()).then(|| app.list.selected.min(visible.len() - 1));
    let title = stations_title(app, visible.len(), selected);
    let rows: Vec<Row> = visible
        .iter()
        .map(|&i| {
            let station = &app.player.stations()[i];
            let quality = station.quality();
            Row {
                number: i + 1,
                name: station.name.as_str(),
                format: quality.format().to_string(),
                rate: quality.bitrate().to_string(),
                container: container_text(station),
                songs: songs_text(station),
            }
        })
        .collect();
    let widths = Widths::of(&rows, app.player.stations().len(), usize::from(area.width));
    // the station that is playing: the one loaded on the renderer, while it plays
    let current = app
        .player
        .playing()
        .filter(|p| p.state.is_playing())
        .and_then(|p| p.station_url.as_deref());
    let items: Vec<ListItem> = visible
        .iter()
        .zip(&rows)
        .enumerate()
        .map(|(n, (&i, row))| {
            let playing = current == Some(app.player.stations()[i].url.as_str());
            station_item(row, playing, selected == Some(n), &widths)
        })
        .collect();
    // two rows of context stay visible above and below the selection while scrolling; the look
    // of the highlighted row is set on the row itself, so no highlight style is used
    let list = List::new(items)
        .block(Block::bordered().title(box_title(title)))
        .highlight_symbol(format!(" {} ", app.glyphs.cursor))
        .scroll_padding(2);
    // the state is kept in the app: the list scrolls only when the selection reaches the edge
    app.list.scroll.select(selected);
    frame.render_stateful_widget(list, area, &mut app.list.scroll);
}

/// What one row of the list shows.
struct Row<'a> {
    number: usize,
    name: &'a str,
    format: String,
    rate: String,
    container: String,
    songs: &'a str,
}

/// The widths of the columns: as wide as their widest entry, and the name takes what is left over.
struct Widths {
    number: usize,
    number_cell: usize,
    name: usize,
    container: usize,
    songs: usize,
    format: usize,
    rate: usize,
}

impl Widths {
    fn of(rows: &[Row], stations: usize, width: usize) -> Widths {
        let widest = |text: fn(&Row) -> usize| rows.iter().map(text).max().unwrap_or(0);
        let number = stations.to_string().len();
        // borders (2), highlight symbol (3), the number up to the name (the name starts at the
        // value column), the spaces between columns and one blank column before the border
        let number_cell = LABEL_WIDTH.max(number + 2);
        let mut widths = Widths {
            number,
            number_cell,
            name: 0,
            container: widest(|r| r.container.chars().count()),
            songs: widest(|r| r.songs.chars().count()),
            format: widest(|r| r.format.chars().count()),
            rate: widest(|r| r.rate.chars().count()),
        };
        let fixed = 2 + 3 + number_cell + 2 + widths.container + 2 + widths.songs + 2;
        widths.name = width
            .saturating_sub(fixed + widths.format + 2 + widths.rate + 1)
            .max(10);
        widths
    }
}

/// The title of the box: where the selection is, how many stations the filter leaves, and the
/// filter that is typed.
fn stations_title(app: &App, shown: usize, selected: Option<usize>) -> String {
    let position = selected.map_or(0, |n| n + 1);
    let total = app.player.stations().len();
    let mut title = if shown == total {
        format!(" Stations {position}/{shown} ")
    } else {
        format!(" Stations {position}/{shown} of {total} ")
    };
    let filtering = app.overlay == Overlay::Filter;
    if filtering || !app.list.filter.is_empty() {
        let cursor = if filtering { "_" } else { "" };
        title.push_str(&format!("/{}{cursor} ", app.list.filter));
    }
    title
}

/// One row. The highlighted row is a white bar with black text. Only the title of the station that
/// plays is another colour on it: green. The rows that are not highlighted have white titles, and
/// green for the one that plays, on the usual background.
fn station_item(row: &Row, playing: bool, highlighted: bool, w: &Widths) -> ListItem<'static> {
    let green = Style::new().fg(Color::Green).add_modifier(Modifier::BOLD);
    let (name_style, column_style, row_style) = match (highlighted, playing) {
        (true, true) => (green, Style::new(), highlight()),
        (true, false) => (Style::new(), Style::new(), highlight()),
        (false, true) => (green, Style::new().fg(Color::DarkGray), Style::new()),
        (false, false) => (
            Style::new().fg(Color::White),
            Style::new().fg(Color::DarkGray),
            Style::new(),
        ),
    };
    let (name_width, container, format, rate) = (w.name, &row.container, &row.format, &row.rate);
    let line = Line::from(vec![
        Span::raw(format!(
            "{:>number$}{}",
            row.number,
            " ".repeat(w.number_cell - w.number),
            number = w.number
        )),
        Span::styled(
            format!("{:<name_width$}", truncate(row.name, name_width)),
            name_style,
        ),
        Span::styled(format!("  {}", in_column(row.songs, w.songs)), column_style),
        Span::styled(
            format!("  {container:<cw$}", cw = w.container),
            column_style,
        ),
        Span::styled(format!("  {format:<fw$}", fw = w.format), column_style),
        Span::styled(format!("  {rate:>rw$} ", rw = w.rate), column_style),
    ]);
    ListItem::new(line).style(row_style)
}

fn highlight() -> Style {
    Style::new().fg(Color::Black).bg(Color::White)
}

/// The full stream URL of the selected station, under the list.
pub(super) fn draw_selected(frame: &mut Frame, app: &App, area: Rect) {
    let Some(station) = app.selected_station() else {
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
