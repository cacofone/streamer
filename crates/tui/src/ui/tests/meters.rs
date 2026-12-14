use super::*;

/// The line of key hints at the bottom of the screen.
fn hint_line(app: &mut App) -> String {
    let cells = render_cells(app, 140, 14);
    line_of(&cells, 13)
}

#[test]
fn the_key_hint_says_p_pause_while_playing_and_p_resume_when_paused() {
    let mut app = app();
    *app.player.playing_mut() = Some(playing_jazz());
    let line = hint_line(&mut app);
    assert!(line.contains("p :Pause"), "{line:?}");
    assert!(!line.contains("p :Resume"));

    let mut paused = playing_jazz();
    paused.state = TransportState::Paused;
    *app.player.playing_mut() = Some(paused);
    let line = hint_line(&mut app);
    assert!(line.contains("p :Resume"), "{line:?}");
    assert!(!line.contains("p :Pause"));

    // and the space bar is not mentioned
    assert!(!line.contains("space"));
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
    if let Some(p) = app.player.playing_mut().as_mut() {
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
    app.player.renderers_mut().clear();
    *app.player.active_mut() = None;
    *app.player.search_mut() = Search::Connecting("Living Room".to_string());
    let screen = render(&mut app, 100, 14);
    assert!(screen.contains("Connecting to Living Room..."), "{screen}");
    *app.player.search_mut() = Search::Scanning;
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
    if let Some(p) = app.player.playing_mut().as_mut() {
        p.volume = Some(35);
    }
    *app.player.buffer_mut() = None;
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
    *app.player.buffer_mut() = Some(status(1000, 0));
    let cells = render_cells(&mut app, 100, 14);
    let state = line_of(&cells, 1);
    assert!(state.contains("Loading  Jazz FM"), "{state:?}");
    let line = line_of(&cells, 3);
    assert!(line.contains("Buffer ██░░░░░░░░  20%"), "{line:?}");
    // and it fills, as time goes by
    *app.player.buffer_mut() = Some(status(4000, 0));
    let line = line_of(&render_cells(&mut app, 100, 14), 3);
    assert!(line.contains("Buffer ████████░░  80%"), "{line:?}");
}

#[test]
fn a_station_that_goes_straight_to_the_renderer_shows_no_buffer_while_loading() {
    let mut app = starting("Jazz FM");
    *app.player.buffer_mut() = None;
    let screen = render(&mut app, 100, 14);
    assert!(screen.contains("Loading  Jazz FM"));
    assert!(!screen.contains("Buffer"));
}

#[test]
fn a_resumed_station_shows_the_buffer_too() {
    // the buffer is what matters most just after a resume
    let mut app = with_meters(35, status(2500, 1500));
    app.player.set_resuming();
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
