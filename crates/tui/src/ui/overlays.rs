use super::*;

pub(super) fn draw_notice(frame: &mut Frame, app: &App, area: Rect) {
    if app.notice.is_none()
        && let Some((done, total)) = app.player.checking()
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

pub(super) fn draw_help(frame: &mut Frame, app: &App, area: Rect) {
    let dim = Style::new().fg(Color::DarkGray);
    // (key, action): the key in the normal colour, what it does dimmed
    let mut spans = vec![Span::raw(" ".repeat(LABEL_COLUMN))];
    for (i, (key, action)) in key_hints(app).into_iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled("  ", dim));
        }
        spans.push(Span::raw(key));
        spans.push(Span::styled(format!(" :{action}"), dim));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// What the help box lists: a heading and, for each key, the key and what it does.
pub(super) type HelpGroup<'a> = (&'a str, Vec<(&'a str, &'a str)>);

/// The width of the three columns of the help box.
pub(super) const HELP_COLUMNS: [usize; 3] = [25, 25, 22];

/// The width of the box when the three groups stand side by side.
pub(super) const HELP_WIDTH: u16 = 80;

/// The box that lists every key, over the screen.
pub(super) fn draw_help_box(frame: &mut Frame, app: &App) {
    let screen = frame.area();
    let groups: Vec<HelpGroup> = help_groups(app.glyphs.arrows);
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
        let [(quit_key, quit), (close_key, close)] = footer_rows();
        let mut spans = vec![key_cell(quit_key)];
        spans.push(Span::styled(
            format!("{quit:<width$}", width = HELP_COLUMNS[0] - LABEL_WIDTH),
            dim,
        ));
        spans.push(key_cell(close_key));
        spans.push(Span::styled(close, dim));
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
        last = footer_rows()
            .into_iter()
            .map(|(key, text)| Line::from(vec![key_cell(key), Span::styled(text, dim)]))
            .collect();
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

pub(super) fn draw_picker(frame: &mut Frame, app: &App) {
    let area = centered(frame.area(), 60, app.player.renderers().len() as u16 + 2);
    let items: Vec<ListItem> = app
        .player
        .renderers()
        .iter()
        .map(|r| {
            let model = r.model.as_deref().unwrap_or("");
            ListItem::new(format!("{}  {}  {model}", r.name, r.place().unwrap_or("")))
        })
        .collect();
    let list = List::new(items)
        .block(
            Block::bordered().title(box_title(
                if app.player.is_searching() {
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
    state.select(Some(
        row.min(app.player.renderers().len().saturating_sub(1)),
    ));
    frame.render_widget(Clear, area);
    frame.render_stateful_widget(list, area, &mut state);
}
