use super::*;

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
    *app.player.checking_mut() = Some((12, 64));
    let screen = render(&mut app, 110, 14);
    assert!(screen.contains("Checking streams: 12/64"));
    // a message has priority over the progress
    app.notice = Some(crate::app::Notice::new("Paused".to_string(), false));
    let screen = render(&mut app, 110, 14);
    assert!(screen.contains("Paused") && !screen.contains("Checking streams"));
}
