use super::*;

#[test]
fn a_long_stream_url_is_shown_in_full_in_the_header() {
    let url = format!("http://example.org/{}", "x".repeat(120));
    let mut app = app();
    *app.player.playing_mut() = Some(Playing {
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
fn text_is_cut_with_an_ellipsis() {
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
        *app.player.playing_mut() = Some(Playing {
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
    *app.player.playing_mut() = Some(Playing {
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
fn the_top_block_has_three_spaces_of_padding_on_the_left() {
    let mut app = app();
    let mut playing = playing_jazz();
    playing.quality = Some(Quality::parse("24-bit/96 kHz | ~320 kbps"));
    playing.container = Some("Ogg FLAC".to_string());
    *app.player.playing_mut() = Some(playing);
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
    playing.quality = Some(Quality::parse("24-bit/96 kHz | ~320 kbps"));
    *app.player.playing_mut() = Some(playing);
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
    *app.player.playing_mut() = Some(Playing {
        state: TransportState::Playing,
        quality: Some(Quality::parse("16-bit/44.1 kHz")),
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
    playing.quality = Some(Quality::parse("24-bit/96 kHz | ~320 kbps"));
    playing.container = Some("Ogg FLAC".to_string());
    *app.player.playing_mut() = Some(playing);
    let cells = render_cells(&mut app, 100, 14);
    let line = line_of(&cells, 2);
    assert!(
        line.contains("Ogg FLAC 24-bit/96 kHz | ~320 kbps"),
        "{line:?}"
    );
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
    *app.player.playing_mut() = Some(playing_jazz());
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
    old.quality = Some(Quality::parse("16-bit/44.1 kHz"));
    *app.player.playing_mut() = Some(old);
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
    app.player.set_resuming();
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
    app.player.set_starting("Rock FM");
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
    app.player.set_resuming();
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

#[test]
fn the_quality_and_stream_labels_are_always_there() {
    let apps: Vec<(&str, App)> = vec![
        ("no renderer", {
            let mut app = app();
            *app.player.search_mut() = Search::Idle;
            app
        }),
        ("nothing read yet", {
            let mut app = app();
            *app.player.renderers_mut() = vec![];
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
            *app.player.playing_mut() = Some(Playing {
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
    *app.player.playing_mut() = Some(Playing {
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
        quality: Some(Quality::parse("24-bit/96 kHz | ~320 kbps")),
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
    *app.player.playing_mut() = Some(playing);
    app
}

#[test]
fn a_station_that_is_starting_shows_what_the_playlist_knows_about_it_except_the_address() {
    let mut app = app();
    app.player.stations_mut()[0].container = Some("Ogg FLAC".to_string());
    app.player.set_starting("Jazz FM");
    let (quality, stream) = quality_and_stream(&mut app);
    assert_eq!(quality, "Ogg FLAC 24-bit/96 kHz | ~320 kbps");
    assert_eq!(
        stream, "",
        "the station's own address is not shown while it starts"
    );
    // a station the playlist does not have: the labels, with nothing in them
    app.player.set_starting("Somewhere Else");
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
