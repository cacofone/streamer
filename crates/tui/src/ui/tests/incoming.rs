use super::*;

/// An app that plays Jazz FM through the stream of this program.
async fn streamed() -> App {
    let mut app = showing(TransportState::Playing);
    let live = std::sync::Arc::new(streamer_core::stream::live::Live::detached(
        streamer_core::stream::live::LiveConfig::new(
            streamer_core::stream::pcm::OutputFormat::HI_RES,
            std::time::Duration::from_secs(5),
        ),
    ));
    *app.player.session_mut() = Some(std::sync::Arc::new(
        streamer_core::session::PcmSession::detached(live).await,
    ));
    if let Some(p) = app.player.playing_mut().as_mut() {
        // the renderer reports the address of the stream, whatever is heard
        p.uri = Some("http://192.168.0.121:49173/stream.wav?start=3".to_string());
        p.station_url = Some("http://example.org/jazz".to_string());
    }
    app
}

#[tokio::test]
async fn a_station_through_this_computer_shows_its_own_address_and_what_is_sent() {
    let mut app = streamed().await;
    let (quality, stream) = quality_and_stream(&mut app);
    assert_eq!(
        stream, "http://example.org/jazz",
        "never the address of the stream"
    );
    assert!(
        quality.contains("⮕  PCM 24-bit/192 kHz | 9216 kbps"),
        "{quality:?}"
    );
    let screen = render(&mut app, 110, 14);
    assert!(
        !screen.contains("stream.wav") && !screen.contains("?start"),
        "{screen}"
    );
}

#[tokio::test]
async fn while_a_station_starts_the_stream_is_blank() {
    let mut app = streamed().await;
    app.player.set_starting("Jazz FM");
    assert_eq!(quality_and_stream(&mut app).1, "");
}

/// A station that loads behind the playing one, at this buffer fill.
fn loading_behind(app: &mut App, held_ms: u64) {
    app.player.set_incoming(streamer_core::player::Incoming {
        name: "Rock FM".to_string(),
        live: None,
        buffer: Some(status(held_ms, 0)),
    });
}

/// The same, once the stream has gone over and the station is heard in `wait`.
fn handed_over(app: &mut App, wait: std::time::Duration) {
    loading_behind(app, 5000);
    app.player.set_handover_in(wait);
}

/// The top block's bottom border: a corner, dashes, a corner.
fn assert_plain_border(line: &str) {
    let inside: String = line
        .chars()
        .skip(1)
        .take(line.chars().count() - 2)
        .collect();
    assert!(
        line.starts_with('└') && line.ends_with('┘') && inside.chars().all(|c| c == '─'),
        "{line:?}"
    );
}

/// Everything of the screen but the contents of the rows that change: the number of rows and
/// where each border is.
fn borders_of(cells: &ratatui::buffer::Buffer) -> Vec<usize> {
    lines_of(cells)
        .iter()
        .enumerate()
        .filter(|(_, l)| l.starts_with(['┌', '└']))
        .map(|(y, _)| y)
        .collect()
}

#[tokio::test]
async fn a_station_that_loads_is_a_meter_under_the_buffer_meter() {
    let mut app = with_meters(50, status(5000, 0));
    loading_behind(&mut app, 3500);
    let cells = render_cells(&mut app, 120, 14);
    assert_plain_border(&line_of(&cells, 5));
    // the row under the Buffer meter ends with the meter, with the cells and the value in
    // the columns of the Buffer meter
    let buffer = line_of(&cells, 3);
    let next = line_of(&cells, 4);
    assert!(
        next.trim_end_matches('│')
            .ends_with("Next Rock FM ███████░░░  70% "),
        "{next:?}"
    );
    assert_eq!(column_of(&next, "█"), column_of(&buffer, "█"));
    assert_eq!(column_of(&next, "%"), column_of(&buffer, "%"));
    // the right ends of the names line up
    let end = |line: &str, name: &str| column_of(line, name) + name.chars().count();
    assert_eq!(end(&next, "Rock FM"), end(&buffer, "Buffer"));
    assert_eq!(end(&next, "Rock FM"), end(&line_of(&cells, 2), "Volume"));
    // the key line offers Esc, and moves nothing
    let keys = line_of(&cells, 13);
    assert!(keys.starts_with("    Esc :Cancel  Enter :Play"), "{keys:?}");
    assert_eq!(
        keys.trim_end().chars().count(),
        "    Esc :Cancel  Enter :Play  p :Pause  s :Stop  +/- :Volume  h :Help  q :Quit"
            .chars()
            .count()
    );
    // the rows of the station that plays are where they were
    assert!(line_of(&cells, 1).contains("Jazz FM"));
    assert!(buffer.contains("Buffer ██████████ 100%"), "{buffer:?}");
    // without a station behind it the row is the Track row alone
    app.player.clear_playback();
    let cells = render_cells(&mut app, 120, 14);
    assert!(!line_of(&cells, 4).contains("Next"));
    assert!(!line_of(&cells, 13).contains("Esc"));
}

#[tokio::test]
async fn once_handed_over_the_meter_is_full_with_the_seconds_on_two_blocks() {
    let mut app = with_meters(50, status(5000, 0));
    handed_over(&mut app, std::time::Duration::from_millis(7_600));
    let cells = render_cells(&mut app, 120, 14);
    assert_plain_border(&line_of(&cells, 5));
    let (buffer, next) = (line_of(&cells, 3), line_of(&cells, 4));
    assert!(
        next.trim_end_matches('│')
            .ends_with("Next Rock FM ████8s████ 100% "),
        "{next:?}"
    );
    // the blocks are in the columns of the Buffer meter's, the seconds on the middle two
    let first = column_of(&buffer, "█");
    assert_eq!(column_of(&next, "█"), first);
    assert_eq!(column_of(&next, "8s"), first + 4);
    let end = |line: &str, name: &str| column_of(line, name) + name.chars().count();
    assert_eq!(end(&next, "Rock FM"), end(&buffer, "Buffer"));
    // black letters on the colour of the bar
    let y = 4;
    for x in [first + 4, first + 5] {
        let cell = &cells[(u16::try_from(x).unwrap(), y)];
        assert_eq!(cell.fg, Color::Black);
        assert_eq!(cell.bg, Color::Green);
    }
    assert_eq!(
        cells[(u16::try_from(first + 3).unwrap(), y)].fg,
        Color::Green
    );
    assert!(!line_of(&cells, 13).contains("Esc"));
}

#[tokio::test]
async fn nothing_changes_when_nothing_loads() {
    let mut app = with_meters(50, status(5000, 0));
    let cells = render_cells(&mut app, 120, 14);
    assert_plain_border(&line_of(&cells, 5));
    let track = line_of(&cells, 4);
    assert!(!track.contains("Next") && !track.contains("Plays"));
    assert!(
        line_of(&cells, 13)
            .trim_end()
            .ends_with("p :Pause  s :Stop  +/- :Volume  h :Help  q :Quit")
    );
    assert!(line_of(&cells, 13).starts_with("    Enter :Play"));
}

#[tokio::test]
async fn the_screen_does_not_change_height_when_a_station_loads() {
    let mut app = with_meters(50, status(5000, 0));
    let without = borders_of(&render_cells(&mut app, 120, 14));
    loading_behind(&mut app, 3500);
    assert_eq!(borders_of(&render_cells(&mut app, 120, 14)), without);
    handed_over(&mut app, std::time::Duration::from_secs(3));
    assert_eq!(borders_of(&render_cells(&mut app, 120, 14)), without);
}

#[tokio::test]
async fn a_long_track_gives_way_to_the_meter() {
    use streamer_core::stream::TrackInfo;
    let mut app = with_meters(50, status(5000, 0));
    *app.player.track_mut() = Some(TrackInfo {
        artist: Some("An Artist With A Very Long Name".to_string()),
        title: Some("A Song Whose Title Goes On And On And On For Quite Some Time".to_string()),
        album: Some("An Album".to_string()),
        ..TrackInfo::default()
    });
    loading_behind(&mut app, 3500);
    let cells = render_cells(&mut app, 100, 14);
    let row = line_of(&cells, 4);
    let dots = row.find('…').expect(&row);
    let next = row.find("Next").unwrap();
    assert!(
        row[..next].trim_end().ends_with('…')
            && row[..dots].chars().count() + 2 < column_of(&row, "Next"),
        "{row:?}"
    );
    // without the station behind it, the whole track is back
    app.player.clear_playback();
    let row = line_of(&render_cells(&mut app, 100, 14), 4);
    assert!(row.contains("An Album") || !row.contains('…'), "{row:?}");
}

#[tokio::test]
async fn the_volume_stays_on_the_quality_row_and_the_text_gives_way() {
    let mut app = streamed().await;
    if let Some(p) = app.player.playing_mut().as_mut() {
        p.quality = Some(Quality::parse("24-bit/192 kHz | ~3790 kbps"));
        p.container = Some("Ogg FLAC".to_string());
        p.volume = Some(35);
        p.muted = Some(false);
    }
    let cells = render_cells(&mut app, 80, 14);
    let lines = lines_of(&cells);
    assert!(lines[2].contains("Volume ████░░░░░░   35"), "{}", lines[2]);
    let title = "┌── Searching for renderers... ";
    assert!(lines[0].starts_with(title), "{}", lines[0]);
    let rest: String = lines[0].chars().skip(title.chars().count()).collect();
    assert!(
        rest.ends_with('┐') && rest.trim_end_matches('┐').chars().all(|c| c == '─'),
        "{}",
        lines[0]
    );
    assert!(!lines.join("\n").contains('⮕'));
    // nothing runs into the meter
    let volume = column_of(&lines[2], "Volume");
    let text: String = lines[2].chars().take(volume).collect();
    assert!(
        text.trim_end().chars().count() + 2 <= volume,
        "{}",
        lines[2]
    );

    // and with room, the output is there
    let cells = render_cells(&mut app, 140, 14);
    assert!(line_of(&cells, 2).contains("⮕"));
}

#[test]
fn the_buffer_of_the_station_that_loads_has_the_colours_of_a_buffer() {
    let mut app = with_meters(50, status(5000, 0));
    for (held, colour) in [
        (500, Color::Red),
        (2500, Color::Yellow),
        (4900, Color::Green),
    ] {
        app.player.set_incoming(streamer_core::player::Incoming {
            name: "Rock FM".to_string(),
            live: None,
            buffer: Some(status(held, 0)),
        });
        let cells = render_cells(&mut app, 110, 14);
        assert_eq!(colour_of(&cells, "█", 4), Some(colour), "{held} ms");
    }
}

#[test]
fn a_stream_that_goes_straight_to_the_renderer_shows_the_address_of_the_station() {
    // no relay: the renderer plays the station's own address, and that is the stream
    let mut app = showing(TransportState::Playing);
    if let Some(p) = app.player.playing_mut().as_mut() {
        p.uri = Some("http://example.org/jazz?token=abc".to_string());
    }
    assert_eq!(
        quality_and_stream(&mut app).1,
        "http://example.org/jazz?token=abc",
        "its own query is part of it"
    );
}

#[test]
fn the_song_of_the_old_station_is_not_shown_while_a_new_one_starts() {
    let mut app = showing(TransportState::Playing);
    *app.player.track_mut() = Some(a_song());
    app.player.set_starting("Rock FM");
    assert_eq!(track_line(&mut app), "");
    assert!(!render(&mut app, 110, 14).contains("Hold Me Now"));
}

#[test]
fn a_very_long_song_does_not_break_the_screen() {
    let mut app = showing(TransportState::Playing);
    *app.player.track_mut() = Some(streamer_core::stream::TrackInfo {
        artist: Some("A".repeat(300)),
        title: Some("T".repeat(300)),
        ..Default::default()
    });
    let cells = render_cells(&mut app, 80, 14);
    // it is cut at the border, and the border is whole
    assert!(line_of(&cells, 4).ends_with('│'));
    assert!(line_of(&cells, 6).contains("Stations"));
}
