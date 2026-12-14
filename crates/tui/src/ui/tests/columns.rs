use super::*;

#[test]
fn the_list_says_which_stations_name_their_songs() {
    let mut app = app();
    app.player.stations_mut()[0].track_info = Some("yes".to_string());
    app.player.stations_mut()[1].track_info = Some("no".to_string());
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

#[test]
fn the_dash_is_in_the_middle_of_the_column() {
    // a column as wide as "Track Info" (10): the dash is the 5th of 10 cells
    let mut app = app();
    app.player.stations_mut()[0].track_info = Some("yes".to_string());
    app.player.stations_mut()[1].track_info = Some("no".to_string());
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
    app.player.stations_mut()[0].track_info = Some("yes".to_string());
    app.player.stations_mut()[0].container = Some("Ogg FLAC".to_string());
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
    app.player.stations_mut()[0].track_info = Some("no".to_string());
    app.player.stations_mut()[1].track_info = Some("no".to_string());
    let screen = render(&mut app, 110, 14);
    assert!(!screen.contains("Track Info"));
    let jazz = screen.lines().find(|l| l.contains("Jazz FM")).unwrap();
    assert!(jazz.contains(" - "), "{jazz}");
}

#[test]
fn a_station_that_was_not_checked_has_a_blank_where_the_others_have_a_dash() {
    let mut app = app();
    app.player.stations_mut()[0].track_info = Some("yes".to_string());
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
    app.player.stations_mut()[0].track_info = Some("yes".to_string());
    app.player.stations_mut()[0].container = Some("Ogg FLAC".to_string());
    app.player.stations_mut()[1].container = Some("Ogg FLAC".to_string());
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
    playing.quality = Some(Quality::parse("24-bit/96 kHz | ~320 kbps"));
    playing.volume = Some(50);
    playing.muted = Some(false);
    *app.player.playing_mut() = Some(playing);
    *app.player.track_mut() = Some(TrackInfo {
        artist: Some("Thompson Twins".to_string()),
        title: Some("Hold Me Now".to_string()),
        ..TrackInfo::default()
    });
    *app.player.buffer_mut() = Some(status(2500, 0));
    app.player.set_incoming(streamer_core::player::Incoming {
        name: "Example Radio | Retro".to_string(),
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
        line(4).contains("Next Example Radio | Retro"),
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
