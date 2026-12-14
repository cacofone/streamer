use super::*;

pub(super) fn draw_stations(frame: &mut Frame, app: &mut App, area: Rect) {
    let visible = app.visible();
    let position = if visible.is_empty() {
        "0".to_string()
    } else {
        format!("{}", app.list.selected.min(visible.len() - 1) + 1)
    };
    let mut title = format!(" Stations {position}/{} ", visible.len());
    if visible.len() != app.player.stations().len() {
        title = format!(
            " Stations {position}/{} of {} ",
            visible.len(),
            app.player.stations().len()
        );
    }
    let filtering = app.overlay == Overlay::Filter;
    if filtering || !app.list.filter.is_empty() {
        let cursor = if filtering { "_" } else { "" };
        title.push_str(&format!("/{}{cursor} ", app.list.filter));
    }

    // the columns are as wide as their widest entry; the name takes what is left over
    let rows: Vec<(usize, &str, String, String, String, &str)> = visible
        .iter()
        .map(|&i| {
            let station = &app.player.stations()[i];
            let quality = station.quality();
            (
                i,
                station.name.as_str(),
                quality.format().to_string(),
                quality.bitrate().to_string(),
                container_text(station),
                songs_text(station),
            )
        })
        .collect();
    let container_width = rows.iter().map(|r| r.4.chars().count()).max().unwrap_or(0);
    let songs_width = rows.iter().map(|r| r.5.chars().count()).max().unwrap_or(0);
    let format_width = rows.iter().map(|r| r.2.chars().count()).max().unwrap_or(0);
    let rate_width = rows.iter().map(|r| r.3.chars().count()).max().unwrap_or(0);
    let number_width = app.player.stations().len().to_string().len();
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
        .player
        .playing()
        .filter(|p| p.state.is_playing())
        .and_then(|p| p.station_url.as_deref());
    let selected = (!visible.is_empty()).then(|| app.list.selected.min(visible.len() - 1));
    let items: Vec<ListItem> = rows
        .iter()
        .enumerate()
        .map(|(row, (i, name, format, rate, container, songs))| {
            let (i, name, format, rate) = (*i, *name, format.as_str(), rate.as_str());
            let station = &app.player.stations()[i];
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
