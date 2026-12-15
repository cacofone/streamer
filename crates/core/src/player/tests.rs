//! The player on its own, without a front end: what it asks for and what it tells. The terminal
//! UI's tests go through it with keys as well.

use super::*;
use crate::upnp::{Service, ServiceKind, TransportState};

fn station(name: &str) -> Station {
    Station {
        name: name.to_string(),
        url: format!("http://example.org/{name}"),
        ..Station::default()
    }
}

fn renderer(name: &str, uuid: &str) -> Renderer {
    let service = Service {
        service_type: "urn:schemas-upnp-org:service:AVTransport:1".to_string(),
        kind: ServiceKind::AVTransport,
        version: 1,
        service_id: String::new(),
        scpd_url: "http://192.0.2.5/scpd".to_string(),
        control_url: "http://192.0.2.5/ctl".to_string(),
        event_sub_url: None,
    };
    Renderer {
        name: name.to_string(),
        model: None,
        uuid: uuid.to_string(),
        address: "192.0.2.5".to_string(),
        location: "http://192.0.2.5/desc.xml".to_string(),
        transport: crate::upnp::AvTransport::new(&service, "192.0.2.5").unwrap(),
        volume: None,
        connection: None,
        local: None,
    }
}

fn status(state: TransportState) -> Msg {
    Msg::Status {
        uuid: "u1".to_string(),
        result: Ok(Playing {
            state,
            ..Playing::default()
        }),
    }
}

fn player_with_renderer() -> Player {
    let mut player = Player::new(vec![station("Jazz"), station("Rock")], None);
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    player.take_events();
    player
}

#[test]
fn nothing_is_played_without_a_renderer_and_the_front_end_is_told_why() {
    let mut player = Player::new(vec![station("Jazz")], None);
    assert!(player.play_index(0).is_empty());
    assert!(matches!(
        player.take_events().as_slice(),
        [Event::StillSearching]
    ));
    *player.search_mut() = Search::Idle;
    assert!(player.stop().is_empty());
    let events = player.take_events();
    assert!(matches!(events.as_slice(), [Event::NoRendererSelected]));
    assert!(events[0].is_problem());
}

#[test]
fn several_renderers_are_to_be_chosen_from_and_the_choice_is_read_at_once() {
    let mut player = Player::new(vec![station("Jazz")], None);
    player.on_msg(Msg::Scanned(Ok(vec![
        renderer("A", "u1"),
        renderer("B", "u2"),
    ])));
    assert!(matches!(
        player.take_events().as_slice(),
        [Event::ChooseRenderer]
    ));
    assert_eq!(player.choose_renderer(1), [Command::Refresh]);
    assert_eq!(player.active_renderer().unwrap().name, "B");
    assert!(player.choose_renderer(5).is_empty(), "no such renderer");
}

#[test]
fn a_station_is_played_and_then_said_to_be_on_already() {
    let mut player = player_with_renderer();
    assert_eq!(player.play_index(1), [Command::Play(station("Rock"))]);
    assert_eq!(player.starting_name(), Some("Rock"));
    assert!(player.play_index(1).is_empty());
    assert!(matches!(
        player.take_events().as_slice(),
        [Event::Already {
            state: Already::Starting,
            ..
        }]
    ));
}

#[test]
fn the_station_started_last_starts_when_the_renderer_is_first_heard_and_is_selected() {
    let saved = SavedStation {
        name: "Rock".to_string(),
        url: station("Rock").url,
        state: SavedState::Playing,
    };
    let mut player = Player::new(vec![station("Jazz"), station("Rock")], None)
        .with_saved_station(Some(saved), true);
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    assert_eq!(
        player.on_msg(status(TransportState::Stopped)),
        [Command::AutoPlay(station("Rock"))]
    );
    assert!(
        player
            .take_events()
            .iter()
            .any(|e| matches!(e, Event::Selected { index: 1 }))
    );
}

#[test]
fn pause_and_resume_follow_what_the_renderer_does() {
    let mut player = player_with_renderer();
    player.on_msg(status(TransportState::Playing));
    assert_eq!(player.pause_action(), PauseAction::Pause);
    assert_eq!(player.pause_or_resume(), [Command::Pause]);
    player.on_msg(status(TransportState::Paused));
    assert_eq!(player.pause_or_resume(), [Command::Resume]);
    assert!(player.is_resuming());
}

#[test]
fn a_cancel_does_nothing_when_nothing_loads_behind() {
    let mut player = player_with_renderer();
    assert!(player.cancel_switch().is_empty());
    assert!(player.take_events().is_empty());
}

#[test]
fn a_check_numbers_the_stations_as_the_playlist_does_and_runs_once_at_a_time() {
    let mut player = player_with_renderer();
    assert_eq!(
        player.check_all(),
        [Command::Check(vec![
            (1, station("Jazz")),
            (2, station("Rock"))
        ])]
    );
    assert_eq!(player.checking(), Some((0, 2)));
    assert!(player.check(&[0]).is_empty());
    assert!(matches!(
        player.take_events().as_slice(),
        [Event::CheckRunning]
    ));
}

#[test]
fn the_volume_and_mute_are_asked_of_the_renderer() {
    let mut player = player_with_renderer();
    assert_eq!(player.volume_up(), [Command::Volume(VOLUME_STEP)]);
    assert_eq!(player.volume_down(), [Command::Volume(-VOLUME_STEP)]);
    assert_eq!(player.toggle_mute(), [Command::Mute(true)]);
}

#[test]
fn after_a_stop_the_resume_button_starts_the_station_again_instead_of_resuming() {
    let mut player = player_with_renderer();
    *player.last_started_mut() = Some(station("Rock").url);
    player.on_msg(Msg::Stopped);
    player.on_msg(status(TransportState::Stopped));
    // the stream that played is gone: asking the renderer to resume it would fail
    assert_eq!(player.pause_or_resume(), [Command::Play(station("Rock"))]);
    assert_eq!(player.starting_name(), Some("Rock"));
    // and once it starts, pause and resume are what they were
    player.on_msg(status(TransportState::Playing));
    *player.playback_mut() = Playback::Idle;
    assert_eq!(player.pause_or_resume(), [Command::Pause]);
}

#[test]
fn a_stop_with_nothing_started_before_has_no_station_to_start() {
    let mut player = player_with_renderer();
    player.on_msg(Msg::Stopped);
    assert_eq!(player.pause_or_resume(), [Command::Resume]);
}

#[test]
fn a_station_the_speaker_fetches_itself_is_a_direct_path() {
    let mut player = player_with_renderer();
    assert_eq!(player.signal_path(), None, "nothing plays");
    *player.playing_mut() = Some(Playing {
        state: TransportState::Playing,
        station_url: Some(station("Rock").url),
        ..Playing::default()
    });
    assert_eq!(player.signal_path(), Some(SignalPath::Direct));
    // something that is not a station of the playlist says nothing about the path
    player.playing_mut().as_mut().unwrap().station_url = None;
    assert_eq!(player.signal_path(), None);
}

/// What a renderer says when it still holds the stream of an earlier run of this program, which
/// nobody serves any more.
fn stale_relay() -> Msg {
    Msg::Status {
        uuid: "u1".to_string(),
        result: Ok(Playing {
            state: TransportState::Playing,
            uri: Some("http://127.0.0.1:49173/stream.wav".to_string()),
            ..Playing::default()
        }),
    }
}

fn saved_rock(state: SavedState) -> SavedStation {
    SavedStation {
        name: "Rock".to_string(),
        url: station("Rock").url,
        state,
    }
}

#[test]
fn a_stream_of_an_earlier_run_does_not_stop_the_saved_station_from_starting() {
    let mut player = Player::new(vec![station("Jazz"), station("Rock")], None)
        .with_saved_station(Some(saved_rock(SavedState::Playing)), true);
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    assert_eq!(
        player.on_msg(stale_relay()),
        [Command::AutoPlay(station("Rock"))]
    );
    assert!(
        !player
            .take_events()
            .iter()
            .any(|e| matches!(e, Event::NotStarted { .. }))
    );
}

#[test]
fn a_restart_without_autostart_shows_the_saved_station_and_starts_nothing() {
    // S2a: the saved station is the current one, stopped; whatever it was doing, nothing plays
    for state in [SavedState::Playing, SavedState::Paused, SavedState::Stopped] {
        let mut player = Player::new(vec![station("Jazz"), station("Rock")], None)
            .with_saved_station(Some(saved_rock(state)), false);
        let commands = player.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
        assert!(
            !commands
                .iter()
                .any(|c| matches!(c, Command::Play(_) | Command::AutoPlay(_))),
            "{state:?}: {commands:?}"
        );
        assert_eq!(
            player.picked_station().map(|s| s.name.as_str()),
            Some("Rock"),
            "{state:?}"
        );
    }
}

#[test]
fn a_saved_station_that_is_gone_from_the_playlist_is_not_shown() {
    // S2b: the station line stays empty
    let player = Player::new(vec![station("Jazz")], None)
        .with_saved_station(Some(saved_rock(SavedState::Stopped)), false);
    assert!(player.picked_station().is_none());
}

#[test]
fn a_play_while_the_saved_speaker_is_still_looked_for_says_so() {
    // N4: the speaker that was used last is waited for at its saved address
    let saved = SavedRenderer {
        name: "Kitchen".to_string(),
        uuid: "u9".to_string(),
        location: "http://192.0.2.9:1400/desc.xml".to_string(),
    };
    let mut player = Player::new(vec![station("Jazz")], None).with_saved_renderer(Some(saved));
    assert!(player.play_index(0).is_empty());
    assert!(matches!(
        player.take_events().as_slice(),
        [Event::StillLookingFor { name }] if name == "Kitchen"
    ));
}

#[test]
fn with_one_change_at_a_time_another_station_waits_while_one_starts() {
    // R14, N3: a station is starting; another one is only told to wait
    let mut player =
        Player::new(vec![station("Jazz"), station("Rock")], None).with_one_change_at_a_time();
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    player.take_events();
    assert_eq!(player.play_index(0), [Command::Play(station("Jazz"))]);
    player.take_events();
    assert!(player.play_index(1).is_empty());
    assert!(matches!(
        player.take_events().as_slice(),
        [Event::ChangeUnderway { station }] if station == "Jazz"
    ));
}

#[test]
fn with_one_change_at_a_time_another_speaker_waits_while_one_starts() {
    let mut player = Player::new(vec![station("Jazz")], None).with_one_change_at_a_time();
    player.on_msg(Msg::Scanned(Ok(vec![
        renderer("Speaker", "u1"),
        renderer("Other", "u2"),
    ])));
    player.choose_renderer(0);
    player.play_index(0);
    player.take_events();
    assert!(player.choose_renderer(1).is_empty());
    assert_eq!(player.active(), Some(0));
    assert!(matches!(
        player.take_events().as_slice(),
        [Event::ChangeUnderway { .. }]
    ));
}

#[test]
fn without_one_change_at_a_time_the_newest_start_wins() {
    let mut player = Player::new(vec![station("Jazz"), station("Rock")], None);
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    player.play_index(0);
    assert_eq!(player.play_index(1), [Command::Play(station("Rock"))]);
}

fn failing_start(fault: StartFault, lines: bool) -> Player {
    let mut player = Player::new(vec![station("Jazz"), station("Rock")], None);
    if lines {
        player = player.with_failure_lines();
    }
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    player.choose_renderer(0);
    player.play_index(0);
    player.take_events();
    player.on_msg(Msg::StartFailed {
        station: "Jazz".to_string(),
        fault,
        error: "no".to_string(),
    });
    player
}

#[test]
fn a_direct_speaker_stopped_from_outside_is_stopped_with_station_and_speaker_kept() {
    // K3-2
    let mut player = Player::new(vec![station("Jazz")], None)
        .with_failure_lines()
        .with_fifo_pause(crate::limits::Limits::default());
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    player.choose_renderer(0);
    player.stream.direct = true;
    player.station_state = SavedState::Playing;
    player.on_msg(status(TransportState::Stopped));
    assert_eq!(player.station_state, SavedState::Playing);
    player.on_msg(status(TransportState::Stopped));
    assert_eq!(player.station_state, SavedState::Stopped);
    assert!(player.active_renderer().is_some());
}

#[test]
fn changing_the_volume_of_a_muted_speaker_unmutes_it() {
    // V3
    let mut player = Player::new(vec![station("Jazz")], None).with_failure_lines();
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    player.choose_renderer(0);
    let mut muted = status(TransportState::Playing);
    if let Msg::Status {
        result: Ok(playing),
        ..
    } = &mut muted
    {
        playing.muted = Some(true);
    }
    player.on_msg(muted);
    let commands = player.volume_up();
    assert!(matches!(
        commands.as_slice(),
        [Command::Mute(false), Command::Volume(_)]
    ));
}

#[test]
fn the_remembered_speaker_is_kept_until_another_one_is_loaded() {
    // S2c-2, S2c-3
    let saved = SavedRenderer {
        name: "Gone".to_string(),
        uuid: "old".to_string(),
        location: "http://127.0.0.1:1/".to_string(),
    };
    let mut player = Player::new(vec![station("Jazz")], None)
        .with_failure_lines()
        .with_saved_renderer(Some(saved.clone()));
    player.on_msg(Msg::Scanned(Ok(vec![renderer("New", "new")])));
    // nothing was loaded: nothing replaces the memory
    assert_eq!(player.renderer_to_save(), None);
    player.choose_renderer(0);
    let now = player
        .renderer_to_save()
        .expect("the loaded speaker is remembered");
    assert_eq!(now.uuid, "new");
}

#[test]
fn waking_up_without_a_session_changes_nothing() {
    // E7-2: a direct speaker plays on by itself
    let mut player = Player::new(vec![station("Jazz")], None).with_failure_lines();
    assert!(player.woke_up().is_empty());
    assert!(player.take_events().is_empty());
}

#[test]
fn a_station_removed_from_the_list_stays_current_while_it_plays_and_is_cleared_once_stopped() {
    // A8
    let mut player = Player::new(vec![station("Jazz"), station("Rock")], None)
        .with_failure_lines()
        .with_saved_station(Some(saved_rock(SavedState::Stopped)), false);
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    player.choose_renderer(0);
    player.on_msg(status(TransportState::Stopped));
    player.take_events();
    assert_eq!(
        player.picked_station().map(|s| s.name.as_str()),
        Some("Rock")
    );
    // Rock is removed from the file while the speaker is stopped: it is no longer current
    let removed = player.replace_stations(vec![station("Jazz")]);
    assert_eq!(removed, [station("Rock").url]);
    assert!(matches!(
        player.take_events().as_slice(),
        [Event::StationsRemoved { names }] if names == &["Rock".to_string()]
    ));
    player.tick();
    assert!(player.picked_station().is_none());
    // an unchanged list removes nothing
    assert!(player.replace_stations(vec![station("Jazz")]).is_empty());
}

#[test]
fn a_speaker_that_does_not_answer_when_loaded_is_marked_and_the_old_one_stays_active() {
    // B8
    let mut player = Player::new(vec![station("Jazz")], None).with_failure_lines();
    player.on_msg(Msg::Scanned(Ok(vec![
        renderer("Speaker", "u1"),
        renderer("Dead", "u2"),
    ])));
    player.choose_renderer(0);
    player.on_msg(status(TransportState::Stopped));
    player.take_events();
    player.choose_renderer(1);
    assert_eq!(
        player.active_renderer().map(|r| r.uuid.as_str()),
        Some("u2")
    );
    player.on_msg(Msg::Status {
        uuid: "u2".to_string(),
        result: Err("no answer".to_string()),
    });
    assert!(matches!(
        player.take_events().as_slice(),
        [Event::SpeakerFailed { speaker, .. }] if speaker == "Dead"
    ));
    assert!(player.is_not_found("u2"));
    assert_eq!(
        player.active_renderer().map(|r| r.uuid.as_str()),
        Some("u1")
    );
}

#[test]
fn a_setting_changed_while_the_speaker_plays_says_it_applies_at_the_next_play() {
    // G1
    let mut player = Player::new(vec![station("Jazz")], None).with_failure_lines();
    player.on_msg(Msg::Scanned(Ok(vec![
        renderer("Speaker", "u1"),
        renderer("Other", "u2"),
    ])));
    player.choose_renderer(0);
    player.on_msg(status(TransportState::Playing));
    player.take_events();
    player.set_quality(0, crate::formats::Quality::Auto);
    assert!(player.take_events().is_empty(), "no change, no message");
    player.set_playback(0, crate::formats::Playback::Direct);
    assert!(matches!(
        player.take_events().as_slice(),
        [Event::AppliesAtNextPlay]
    ));
    // a speaker that is not active is only set (G2)
    player.set_playback(1, crate::formats::Playback::Direct);
    assert!(player.take_events().is_empty());
}

#[test]
fn a_speaker_that_refuses_the_volume_while_stopped_locks_its_controls_until_it_plays() {
    // V2, N2
    let volume_failed = || {
        Msg::Failed(Failure::Failed {
            action: Action::Volume,
            error: "not now".to_string(),
        })
    };
    let mut player = Player::new(vec![station("Jazz")], None).with_failure_lines();
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    player.choose_renderer(0);
    player.take_events();
    assert!(!player.volume_locked());
    player.on_msg(volume_failed());
    assert!(matches!(
        player.take_events().as_slice(),
        [Event::VolumeLocked { speaker }] if speaker == "Speaker"
    ));
    assert!(player.volume_locked());
    // it plays: the lock ends
    player.on_msg(status(TransportState::Playing));
    assert!(!player.volume_locked());
    // without the switch a refused volume is only said
    let mut old = Player::new(vec![station("Jazz")], None);
    old.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    old.choose_renderer(0);
    old.take_events();
    old.on_msg(volume_failed());
    assert!(matches!(
        old.take_events().as_slice(),
        [Event::Failed(Failure::Failed { .. })]
    ));
    assert!(!old.volume_locked());
}

#[test]
fn a_station_that_fails_is_marked_down_until_it_plays() {
    // A7, E1
    let mut player = failing_start(StartFault::Station, true);
    assert_eq!(player.down_urls(), [station("Jazz").url]);
    // a speaker failure and a refused stream do not mark the station
    let player2 = failing_start(StartFault::Speaker, true);
    assert!(player2.down_urls().is_empty());
    // a start that works takes the mark away
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    assert_eq!(player.down_urls().len(), 1);
}

#[test]
fn a_station_failure_empties_the_station_line_and_keeps_the_speaker() {
    // R17, E1
    let mut player = failing_start(StartFault::Station, true);
    assert!(matches!(
        player.take_events().as_slice(),
        [Event::StationFailed { station, .. }] if station == "Jazz"
    ));
    assert!(player.picked_station().is_none());
    assert!(player.active_renderer().is_some());
    assert!(player.starting_name().is_none());
}

#[test]
fn a_speaker_failure_empties_the_speaker_line_and_keeps_the_station() {
    // R17, E3
    let mut player = failing_start(StartFault::Speaker, true);
    assert!(matches!(
        player.take_events().as_slice(),
        [Event::SpeakerFailed { speaker, .. }] if speaker == "Speaker"
    ));
    assert!(player.active_renderer().is_none());
    assert_eq!(
        player.picked_station().map(|s| s.name.as_str()),
        Some("Jazz")
    );
}

#[test]
fn a_refused_stream_clears_nothing() {
    // R17, E2
    let mut player = failing_start(StartFault::Stream, true);
    assert!(matches!(
        player.take_events().as_slice(),
        [Event::StreamRefused { .. }]
    ));
    assert!(player.active_renderer().is_some());
    assert_eq!(
        player.picked_station().map(|s| s.name.as_str()),
        Some("Jazz")
    );
}

#[test]
fn without_failure_lines_a_failed_start_is_only_said_and_clears_nothing() {
    for fault in [StartFault::Station, StartFault::Speaker, StartFault::Stream] {
        let mut player = failing_start(fault, false);
        assert!(matches!(
            player.take_events().as_slice(),
            [Event::Failed(Failure::Failed { .. })]
        ));
        assert!(player.active_renderer().is_some());
    }
}

#[test]
fn with_failure_lines_a_lone_speaker_is_not_made_active_by_itself() {
    // R10: it only appears in the list; without the switch the old rule stays
    let mut player = Player::new(vec![station("Jazz")], None).with_failure_lines();
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    assert!(player.active_renderer().is_none());
    assert_eq!(player.renderers().len(), 1);
    let mut old = Player::new(vec![station("Jazz")], None);
    old.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    assert!(old.active_renderer().is_some());
}

#[test]
fn a_speaker_that_a_search_misses_stays_in_the_list_and_is_marked_after_gone() {
    // K7: not removed at once; marked once it has been missing for GONE
    let limits = crate::limits::Limits {
        gone: std::time::Duration::from_millis(30),
        ..crate::limits::Limits::default()
    };
    let mut player = Player::new(vec![station("Jazz")], None)
        .with_failure_lines()
        .with_fifo_pause(limits);
    player.on_msg(Msg::Scanned(Ok(vec![
        renderer("Kitchen", "u1"),
        renderer("Hall", "u2"),
    ])));
    // the next search finds only the kitchen: the hall stays, not marked yet
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Kitchen", "u1")])));
    assert_eq!(player.renderers().len(), 2);
    assert!(!player.is_not_found("u2"));
    std::thread::sleep(std::time::Duration::from_millis(60));
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Kitchen", "u1")])));
    assert_eq!(player.renderers().len(), 2);
    assert!(player.is_not_found("u2"));
    assert!(!player.is_not_found("u1"));
    // it answers again: the mark goes
    player.on_msg(Msg::Scanned(Ok(vec![
        renderer("Kitchen", "u1"),
        renderer("Hall", "u2"),
    ])));
    assert!(!player.is_not_found("u2"));
}

#[test]
fn a_speaker_that_was_lost_is_not_made_active_again_when_it_is_found() {
    // K2: the only speaker went away and returns: it appears in the list, nothing activates it
    let mut player = failing_start(StartFault::Speaker, true);
    assert!(player.active_renderer().is_none());
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    assert!(!player.is_not_found("u1"));
    assert!(player.active_renderer().is_none());
    // loading it makes it active, and a later search keeps it so
    player.choose_renderer(0);
    assert!(player.active_renderer().is_some());
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    assert!(player.active_renderer().is_some());
}

#[test]
fn a_speaker_failure_marks_the_speaker_not_found_and_searches_again() {
    // E3
    let player = failing_start(StartFault::Speaker, true);
    assert!(player.is_not_found("u1"));
}

#[test]
fn a_tick_with_no_stream_does_not_make_a_station_failure() {
    // P8: only a station that has been silent for RECONNECT fails; with nothing playing nothing does
    let mut player = Player::new(vec![station("Jazz")], None).with_failure_lines();
    player.tick();
    assert!(player.take_events().is_empty());
}

#[test]
fn after_a_restart_play_starts_the_saved_station_instead_of_resuming_a_stream_that_is_gone() {
    let mut player = Player::new(vec![station("Jazz"), station("Rock")], None)
        .with_saved_station(Some(saved_rock(SavedState::Playing)), false);
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    player.on_msg(stale_relay());
    // the speaker says it plays, but nothing serves what it holds
    assert!(!player.is_playing());
    assert_eq!(player.pause_action(), PauseAction::Resume);
    assert_eq!(player.pause_or_resume(), [Command::Play(station("Rock"))]);
}

#[test]
fn a_card_that_was_left_for_another_speaker_is_started_again_not_resumed() {
    let mut player = Player::new(vec![station("Jazz"), station("Rock")], None)
        .with_saved_station(Some(saved_rock(SavedState::Playing)), false);
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Card", "u1")])));
    // the card still holds the address of a pipe that nobody serves any more
    player.on_msg(Msg::Status {
        uuid: "u1".to_string(),
        result: Ok(Playing {
            state: TransportState::Stopped,
            uri: Some("pipe://local/stream.wav".to_string()),
            ..Playing::default()
        }),
    });
    assert_eq!(player.pause_or_resume(), [Command::Play(station("Rock"))]);
}

#[test]
fn a_picked_station_is_started_by_play_and_is_let_go_then() {
    let mut player = Player::new(vec![station("Jazz"), station("Rock")], None);
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    player.pick_index(1);
    assert_eq!(
        player.picked_station().map(|s| s.name.as_str()),
        Some("Rock")
    );
    assert_eq!(player.pause_or_resume(), [Command::Play(station("Rock"))]);
    assert_eq!(player.picked_url(), None);
}

#[test]
fn a_stream_of_another_computer_is_left_alone() {
    let mut player = Player::new(vec![station("Rock")], None)
        .with_saved_station(Some(saved_rock(SavedState::Playing)), true);
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    let other = Msg::Status {
        uuid: "u1".to_string(),
        result: Ok(Playing {
            state: TransportState::Playing,
            uri: Some("http://192.0.2.77:49173/stream.wav".to_string()),
            ..Playing::default()
        }),
    };
    assert!(player.on_msg(other).is_empty());
    assert!(player.is_playing());
}

#[test]
fn what_the_file_knows_of_a_speaker_is_read_back_and_forgotten_on_request() {
    use crate::config::SavedFormat;
    use crate::formats::Playback;
    use crate::stream::pcm::OutputFormat;
    let saved = SavedFormat {
        rate: Some(96_000),
        bits: Some(24),
        playback: Playback::Direct,
        ..SavedFormat::default()
    };
    let formats = std::collections::BTreeMap::from([("u1".to_string(), saved)]);
    let mut player = Player::new(vec![station("Jazz")], None).with_known_formats(formats);
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    assert_eq!(
        player.format_limit(0),
        Some(OutputFormat {
            rate: 96_000,
            bits: 24
        })
    );
    assert_eq!(player.speaker_settings(0).playback, Playback::Direct);
    // a speaker that is not in the list has no limit and the defaults
    assert_eq!(player.format_limit(5), None);
    assert_eq!(player.speaker_settings(5), Default::default());
    // forgetting the limit keeps what was chosen
    player.forget_format_limit(0);
    player.forget_format_limit(5);
    assert_eq!(player.format_limit(0), None);
    assert_eq!(player.speaker_settings(0).playback, Playback::Direct);
}

/// A direct speaker (it has no buffer of ours) that plays Jazz, with a second speaker to move to.
fn playing_direct() -> Player {
    let mut player = Player::new(vec![station("Jazz")], None)
        .with_failure_lines()
        .with_fifo_pause(crate::limits::Limits::default());
    player.on_msg(Msg::Scanned(Ok(vec![
        renderer("Speaker", "u1"),
        renderer("Other", "u2"),
    ])));
    player.choose_renderer(0);
    player.last_started = Some("http://example.org/Jazz".to_string());
    player.stream.direct = true;
    player.on_msg(status(TransportState::Playing));
    player.take_events();
    player
}

#[test]
fn pausing_a_direct_speaker_stops_it_and_says_it_plays_live_again() {
    let mut player = playing_direct();
    assert!(matches!(
        player.pause_feeding().as_deref(),
        Some([Command::Stop])
    ));
    assert!(matches!(
        player.take_events().as_slice(),
        [Event::DirectPaused]
    ));
}

#[test]
fn moving_a_direct_speaker_starts_the_station_afresh_on_the_new_one() {
    let mut player = playing_direct();
    let commands = player.move_to_speaker(1).expect("something is moved");
    assert_eq!(
        player.active_renderer().map(|r| r.uuid.as_str()),
        Some("u2")
    );
    assert!(!player.stream.direct);
    assert!(matches!(
        commands.as_slice(),
        [Command::StopSpeaker(old), Command::Play(_)] if old == "u1"
    ));
}

#[test]
fn moving_with_nothing_playing_moves_nothing() {
    let mut player = Player::new(vec![station("Jazz")], None);
    player.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    assert!(player.move_to_speaker(0).is_none());
    // a speaker that is not in the list
    assert!(player.move_to_speaker(7).is_none());
}

#[test]
fn resuming_a_pause_without_a_buffer_starts_the_station_again() {
    let mut player = playing_direct();
    player.hold.pause = Some(PauseReason::User);
    let commands = player.resume_paused();
    assert!(matches!(commands.as_slice(), [Command::Play(_)]));
    assert!(player.pause_reason().is_none());
}

#[test]
fn resuming_a_pause_whose_station_left_the_list_only_clears_it() {
    let mut player = playing_direct();
    player.last_started = Some("http://example.org/Gone".to_string());
    player.hold.pause = Some(PauseReason::User);
    assert!(player.resume_paused().is_empty());
    assert!(player.pause_reason().is_none());
}

fn status_error() -> Msg {
    Msg::Status {
        uuid: "u1".to_string(),
        result: Err("timed out".to_string()),
    }
}

#[test]
fn a_direct_speaker_that_stops_answering_for_too_long_is_gone_and_the_station_is_stopped() {
    let limits = crate::limits::Limits {
        gone: Duration::ZERO,
        ..crate::limits::Limits::default()
    };
    let mut player = playing_direct().with_fifo_pause(limits);
    player.on_msg(status_error());
    assert!(
        player
            .take_events()
            .iter()
            .any(|e| matches!(e, Event::SpeakerGone { speaker } if speaker == "Speaker"))
    );
    assert_eq!(player.station_state, SavedState::Stopped);
    assert!(player.active_renderer().is_none());
    assert!(!player.stream.direct);
}

#[test]
fn a_speaker_that_does_not_answer_yet_is_given_time() {
    let mut player = playing_direct();
    player.on_msg(status_error());
    assert!(
        !player
            .take_events()
            .iter()
            .any(|e| matches!(e, Event::SpeakerGone { .. }))
    );
    assert!(player.active_renderer().is_some());
}

#[test]
fn a_move_that_failed_pauses_with_the_reason_of_who_was_at_fault() {
    let mut player = playing_direct();
    player.on_msg(Msg::MoveFailed {
        fault: Fault::Stream,
        error: "no".to_string(),
    });
    assert!(matches!(
        player.pause_reason(),
        Some(PauseReason::Refused(why)) if why == "no"
    ));
    // a speaker that failed is left, and is marked as not found
    let mut player = playing_direct();
    player.on_msg(Msg::MoveFailed {
        fault: Fault::Speaker,
        error: "silent".to_string(),
    });
    assert!(matches!(
        player.pause_reason(),
        Some(PauseReason::SpeakerFailed(why)) if why == "silent"
    ));
    assert!(player.active_renderer().is_none());
}

#[test]
fn pausing_when_nothing_plays_does_nothing_and_neither_does_resuming() {
    let mut player = Player::new(vec![station("Jazz")], None);
    assert!(player.pause_feeding().is_none());
    assert!(player.resume_paused().is_empty());
}

/// Jazz plays through a buffer of ours that has never been given audio: the station is silent.
async fn playing_silent() -> Player {
    use crate::stream::live::{Live, LiveConfig};
    use crate::stream::pcm::OutputFormat;
    use std::time::Duration;
    let mut player = playing_direct();
    player.stream.direct = false;
    let live = Live::detached(LiveConfig::new(
        OutputFormat::HI_RES,
        Duration::from_millis(100),
    ));
    player.stream.session = Some(Arc::new(
        crate::session::PcmSession::detached(Arc::new(live)).await,
    ));
    // a station that sends nothing for this long has failed
    player.limits.reconnect = Duration::ZERO;
    player
}

#[tokio::test]
async fn a_station_that_stops_sending_has_failed_and_is_marked_down() {
    let mut player = playing_silent().await;
    player.tick_station_silent();
    assert!(player.stream.session.is_none());
    assert!(
        player
            .down_urls()
            .contains(&"http://example.org/Jazz".to_string())
    );
    assert!(player.last_started_url().is_none());
    assert!(player.take_events().iter().any(|event| matches!(
        event,
        Event::StationFailed { station, .. } if station == "Jazz"
    )));
    assert!(matches!(
        player.playing().map(|p| &p.state),
        Some(TransportState::Stopped)
    ));
}

#[tokio::test]
async fn a_station_that_is_waited_for_in_a_pause_is_not_failed_yet() {
    let mut player = playing_silent().await;
    player.pause_feeding();
    player.tick_station_silent();
    assert!(player.stream.session.is_some());
}

#[tokio::test]
async fn resuming_a_pause_whose_station_went_silent_starts_it_afresh() {
    let mut player = playing_silent().await;
    player.pause_feeding();
    let commands = player.resume_paused();
    assert!(
        matches!(commands.as_slice(), [Command::Play(_) | Command::Switch(_)]),
        "{commands:?}"
    );
    assert!(player.pause_reason().is_none());
    assert!(player.stream.session.is_none());
}

#[test]
fn a_configuration_that_cannot_be_written_is_told_for_the_renderer_and_for_the_station() {
    let dir = std::env::temp_dir().join(format!("player-save-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // a file where a folder should be: nothing can be written below it
    let blocker = dir.join("blocker");
    std::fs::write(&blocker, "x").unwrap();
    let mut player = playing_direct().with_config_path(Some(blocker.join("config.toml")));
    player.station_state = crate::config::SavedState::Playing;
    player.save_config();
    let events = player.take_events();
    let told = |target| {
        events
            .iter()
            .any(|event| matches!(event, Event::SaveFailed { what, .. } if *what == target))
    };
    assert!(told(SaveTarget::Renderer), "{events:?}");
    assert!(told(SaveTarget::Station), "{events:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_station_that_does_not_fill_is_marked_down_and_one_that_the_speaker_refused_is_not() {
    let mut player = playing_direct();
    let _ = player.on_msg(Msg::SwitchFailed {
        station: "Jazz".to_string(),
        failure: SwitchFailure::Renderer("no".to_string()),
    });
    assert!(player.down_urls().is_empty());
    let _ = player.on_msg(Msg::SwitchFailed {
        station: "Jazz".to_string(),
        failure: SwitchFailure::Station("no data".to_string()),
    });
    assert_eq!(player.down_urls(), ["http://example.org/Jazz".to_string()]);
}

#[test]
fn a_lower_quality_and_a_search_that_failed_or_found_nothing_are_told() {
    let mut player = Player::new(vec![station("Jazz")], None);
    let _ = player.on_msg(Msg::LowerQuality {
        station: "Jazz".to_string(),
    });
    let _ = player.on_msg(Msg::Scanned(Err("no network".to_string())));
    let _ = player.on_msg(Msg::Scanned(Ok(Vec::new())));
    let events = player.take_events();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::LowerQuality { .. }))
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::SearchFailed(t) if t == "no network"))
    );
    assert!(events.iter().any(|e| matches!(e, Event::NoRenderers)));
    assert!(matches!(player.search(), Search::Idle));
}

#[test]
fn a_stop_while_the_stream_is_held_keeps_what_was_started_last() {
    let mut player = playing_direct();
    *player.playback_mut() = Playback::Held("http://example.org/Jazz".to_string());
    *player.last_started_mut() = None;
    let commands = player.on_msg(Msg::Stopped);
    assert_eq!(commands, [Command::Refresh]);
    assert_eq!(player.last_started_url(), Some("http://example.org/Jazz"));
}

#[tokio::test]
async fn the_meters_read_the_buffer_of_the_station_that_loads_and_of_the_one_behind() {
    use crate::stream::live::{Live, LiveConfig};
    use crate::stream::pcm::OutputFormat;
    let live = || {
        Arc::new(Live::detached(LiveConfig::new(
            OutputFormat::HI_RES,
            std::time::Duration::from_millis(100),
        )))
    };
    let mut player = Player::new(vec![station("Jazz")], None);
    player.playback = Playback::Starting {
        name: "Jazz".to_string(),
        loading: Some(live()),
    };
    player.sync_meters();
    assert!(player.buffer().is_some());
    player.set_incoming(Incoming {
        name: "Rock".to_string(),
        live: Some(live()),
        buffer: None,
    });
    player.sync_meters();
    assert!(player.incoming().is_some_and(|i| i.buffer.is_some()));
}

#[test]
fn a_format_that_is_learned_but_cannot_be_saved_is_told() {
    let dir = std::env::temp_dir().join(format!("player-format-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let blocker = dir.join("blocker");
    std::fs::write(&blocker, "x").unwrap();
    let mut player = playing_direct().with_config_path(Some(blocker.join("config.toml")));
    player.set_quality(0, crate::formats::Quality::Auto);
    player.set_playback(0, crate::formats::Playback::Direct);
    player.save_config();
    assert!(player.take_events().iter().any(|e| matches!(
        e,
        Event::SaveFailed {
            what: SaveTarget::Renderer,
            ..
        }
    )));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn what_is_asked_of_a_station_that_is_not_in_the_list_is_nothing() {
    let mut player = playing_direct();
    assert!(player.play_index(99).is_empty());
}

#[test]
fn a_stop_ends_a_move_that_is_under_way_and_a_pause_waits_for_a_start() {
    let mut player = playing_direct();
    player.stream.moving = true;
    player.set_starting("Jazz");
    assert_eq!(player.stop(), [Command::Stop]);
    assert!(matches!(player.playback, Playback::Idle));
    assert!(!player.stream.moving);
    // a station that is starting is neither paused nor resumed
    player.set_starting("Jazz");
    assert!(player.pause_or_resume().is_empty());
}

#[test]
fn a_pause_during_a_switch_waits_for_the_switch_when_one_change_at_a_time_is_wanted() {
    let mut player = playing_direct().with_one_change_at_a_time();
    player.set_incoming(Incoming {
        name: "Rock".to_string(),
        live: None,
        buffer: None,
    });
    assert!(player.pause_or_resume().is_empty());
    assert_eq!(player.change_underway().as_deref(), Some("Rock"));
}
