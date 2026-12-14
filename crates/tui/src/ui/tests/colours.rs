use super::*;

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

/// The look of the names "Jazz FM" and "Rock FM" for a playing state and a selected row:
/// (colour of the text, colour of the background) of each.
fn looks(state: TransportState, selected: usize) -> ((Color, Color), (Color, Color)) {
    let mut app = app();
    let mut playing = playing_jazz();
    playing.state = state;
    *app.player.playing_mut() = Some(playing);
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
    *app.player.playing_mut() = Some(playing_jazz());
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
    *app.player.playing_mut() = Some(Playing {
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
    *app.player.playing_mut() = Some(Playing {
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
    *app.player.playing_mut() = Some(Playing {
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
    *app.player.playing_mut() = Some(Playing {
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
