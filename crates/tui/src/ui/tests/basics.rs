use super::*;

#[test]
fn the_stations_and_the_help_are_shown() {
    let screen = render(&mut app(), 100, 12);
    assert!(screen.contains("Stations 1/2"));
    assert!(screen.contains("Jazz FM") && screen.contains("24-bit/96 kHz"));
    assert!(screen.contains("~320 kbps"));
    // only the selected station shows its stream URL
    assert_eq!(screen.matches("http://example.org/jazz").count(), 1);
    assert!(!screen.contains("http://example.org/rock"));
    assert!(screen.contains("Searching for renderers"));
    assert!(screen.contains("p :Resume"), "nothing plays yet");
    assert!(!screen.contains("space"));
    assert!(screen.contains("h :Help"));
}

#[test]
fn the_playing_state_and_volume_are_shown() {
    let mut app = app();
    *app.player.playing_mut() = Some(Playing {
        state: TransportState::Playing,
        title: Some("Jazz FM".to_string()),
        uri: Some("http://example.org/jazz".to_string()),
        position: Some("0:05:58".to_string()),
        quality: Some(Quality::parse("24-bit/96 kHz | ~320 kbps")),
        volume: Some(35),
        muted: Some(false),
        ..Playing::default()
    });
    let screen = render(&mut app, 100, 12);
    assert!(screen.contains("Playing"));
    assert!(screen.contains("0:05:58"));
    assert!(screen.contains("Volume ████░░░░░░   35"));
    assert!(screen.contains("Playing  Jazz FM"));
    assert!(screen.contains("Quality"));
    assert!(
        !screen.contains('►'),
        "no play symbol: the name is what is highlighted"
    );
}
