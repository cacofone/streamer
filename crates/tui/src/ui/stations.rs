use super::*;

pub(super) fn draw_stations(frame: &mut Frame, app: &mut App, area: Rect) {
    let visible = app.visible();
    let stations = app.player.stations();
    let selected = (!visible.is_empty()).then(|| app.list.selected.min(visible.len() - 1));
    let title = stations_title(app, visible.len(), selected);
    let cells: Vec<[String; 4]> = visible.iter().map(|&i| cells(&stations[i])).collect();
    let widths = Widths::of(&cells, stations.len(), usize::from(area.width));
    // the station that is playing: the one loaded on the renderer, while it plays
    let current = app
        .player
        .playing()
        .filter(|p| p.state.is_playing())
        .and_then(|p| p.station_url.as_deref());
    let items: Vec<ListItem> = visible
        .iter()
        .zip(&cells)
        .enumerate()
        .map(|(n, (&i, cells))| {
            let playing = current == Some(stations[i].url.as_str());
            station_item(
                i,
                &stations[i].name,
                cells,
                (playing, selected == Some(n)),
                &widths,
            )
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

/// The columns after the name: songs, container, format and bitrate.
fn cells(station: &streamer_core::playlist::Station) -> [String; 4] {
    let quality = station.quality();
    [
        songs_text(station).to_string(),
        container_text(station),
        quality.format().to_string(),
        quality.bitrate().to_string(),
    ]
}

/// The widths of the columns: as wide as their widest entry, and the name takes what is left over.
struct Widths {
    number: usize,
    number_cell: usize,
    name: usize,
    cells: [usize; 4],
}

impl Widths {
    fn of(rows: &[[String; 4]], stations: usize, width: usize) -> Widths {
        let cells = [0, 1, 2, 3].map(|n| {
            rows.iter()
                .map(|row| row[n].chars().count())
                .max()
                .unwrap_or(0)
        });
        let number = stations.to_string().len();
        let number_cell = LABEL_WIDTH.max(number + 2);
        // borders (2), highlight symbol (3), the number up to the name (the name starts at the
        // value column), the spaces between columns and one blank column before the border
        let fixed = 2 + 3 + number_cell + cells.iter().map(|c| c + 2).sum::<usize>() + 1;
        Widths {
            number,
            number_cell,
            name: width.saturating_sub(fixed).max(10),
            cells,
        }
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
fn station_item(
    index: usize,
    name: &str,
    cells: &[String; 4],
    (playing, highlighted): (bool, bool),
    w: &Widths,
) -> ListItem<'static> {
    let title = match (playing, highlighted) {
        (true, _) => GREEN_BOLD,
        (false, true) => Style::new(),
        (false, false) => Style::new().fg(Color::White),
    };
    let (columns, bar) = if highlighted {
        (Style::new(), Style::new().fg(Color::Black).bg(Color::White))
    } else {
        (DIM, Style::new())
    };
    let [songs, container, format, rate] = cells;
    let [songs_w, container_w, format_w, rate_w] = w.cells;
    let gap = " ".repeat(w.number_cell - w.number);
    let line = Line::from(vec![
        Span::raw(format!("{:>1$}{gap}", index + 1, w.number)),
        Span::styled(format!("{:<1$}", truncate(name, w.name), w.name), title),
        Span::styled(format!("  {}", in_column(songs, songs_w)), columns),
        Span::styled(format!("  {container:<container_w$}"), columns),
        Span::styled(format!("  {format:<format_w$}"), columns),
        Span::styled(format!("  {rate:>rate_w$} "), columns),
    ]);
    ListItem::new(line).style(bar)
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
