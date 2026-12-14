use super::*;

#[test]
fn the_song_is_shown_with_its_artist_and_what_else_the_station_says() {
    let mut app = showing(TransportState::Playing);
    *app.player.track_mut() = Some(a_song());
    assert_eq!(
        track_line(&mut app),
        "Thompson Twins – Hold Me Now  Greatest Hits (1996) · Pop Rock"
    );
    // the song is in bold and the rest is dim, so that the song stands out
    let cells = render_cells(&mut app, 110, 14);
    let line = line_of(&cells, 4);
    let at = line.chars().position(|c| c == 'T').unwrap_or(0);
    let song_at = line
        .find("Thompson")
        .map(|b| line[..b].chars().count())
        .unwrap();
    let album_at = line
        .find("Greatest")
        .map(|b| line[..b].chars().count())
        .unwrap();
    assert!(
        cells[(song_at as u16, 4)]
            .modifier
            .contains(ratatui::style::Modifier::BOLD)
    );
    assert_eq!(cells[(album_at as u16, 4)].fg, Color::DarkGray);
    let _ = at;
}

#[test]
fn a_station_that_puts_everything_in_the_title_is_shown_as_it_says() {
    let mut app = showing(TransportState::Playing);
    *app.player.track_mut() = Some(streamer_core::stream::TrackInfo {
        title: Some("Three Days Grace - Break".to_string()),
        ..Default::default()
    });
    assert_eq!(track_line(&mut app), "Three Days Grace - Break");
}

#[test]
fn the_song_that_a_renderer_reports_is_shown_when_the_relay_has_none() {
    // a stream that goes straight to the renderer: the renderer read the song itself
    let mut app = showing(TransportState::Playing);
    if let Some(p) = app.player.playing_mut().as_mut() {
        p.track = Some(a_song());
    }
    *app.player.track_mut() = None;
    assert!(track_line(&mut app).starts_with("Thompson Twins – Hold Me Now"));
    // and when both have one, the relay's, which is timed with the audio, is the one
    *app.player.track_mut() = Some(streamer_core::stream::TrackInfo {
        artist: Some("Someone Else".to_string()),
        title: Some("Another Song".to_string()),
        ..Default::default()
    });
    assert!(track_line(&mut app).starts_with("Someone Else – Another Song"));
}

#[test]
fn the_track_label_is_always_there_and_the_song_only_when_there_is_one() {
    let mut app = showing(TransportState::Playing);
    *app.player.track_mut() = None;
    assert_eq!(track_line(&mut app), "");
    // an empty song is no song
    *app.player.track_mut() = Some(streamer_core::stream::TrackInfo::default());
    assert_eq!(track_line(&mut app), "");
    // nothing but the album: no headline, the details alone
    *app.player.track_mut() = Some(streamer_core::stream::TrackInfo {
        album: Some("Only An Album".to_string()),
        ..Default::default()
    });
    assert_eq!(track_line(&mut app), "Only An Album");
}

#[test]
fn a_station_that_sends_empty_tags_as_quotation_marks_shows_a_blank_track_line() {
    // as the relay reads them: ARTIST="" and TITLE=""
    let comments = vec![
        ("artist".to_string(), "\"\"".to_string()),
        ("title".to_string(), "\"\"".to_string()),
        ("album".to_string(), "\"\"".to_string()),
    ];
    let mut app = showing(TransportState::Playing);
    *app.player.track_mut() = Some(streamer_core::stream::TrackInfo::from_comments(&comments));
    assert_eq!(track_line(&mut app), "");
    assert!(
        !render(&mut app, 110, 14).contains("\"\""),
        "no bare quotation marks"
    );
}
