use super::notice::{FADE, hold_time};
use super::*;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::sync::Arc;
use streamer_core::check::Checked;
use streamer_core::config::SavedState;
use streamer_core::player::{
    Action, Done, Failure, PauseAction, Playback, Playing, Search, SwitchFailure,
};
use streamer_core::playlist::Quality;
use streamer_core::renderer::Renderer;
use streamer_core::session::PcmSession;
use streamer_core::stream::TrackInfo;
use streamer_core::stream::live::Live;
use streamer_core::stream::live::LiveConfig;
use streamer_core::stream::pcm::OutputFormat;
use streamer_core::upnp::TransportState;
use streamer_core::upnp::{Service, ServiceKind};

/// A command that failed.
fn failed(error: &str) -> Msg {
    Msg::Failed(Failure::Failed {
        action: Action::Play,
        error: error.to_string(),
    })
}

/// A start behind a station that plays that failed.
fn switch_failed(error: &str) -> Msg {
    Msg::SwitchFailed {
        station: "Rock".to_string(),
        failure: SwitchFailure::Station(error.to_string()),
    }
}

/// Whether the buffer of the station that is starting is known already.
fn is_loading_buffer(app: &App) -> bool {
    matches!(
        app.player.playback(),
        Playback::Starting {
            loading: Some(_),
            ..
        }
    )
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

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
        transport: streamer_core::upnp::AvTransport::new(&service, "192.0.2.5").unwrap(),
        volume: None,
        connection: None,
        local: None,
    }
}

fn app_with_renderer() -> App {
    let mut app = App::new(
        vec![station("Jazz"), station("Rock"), station("Jazz Live")],
        None,
    );
    app.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    app
}

#[test]
fn the_only_renderer_is_chosen_and_refreshed() {
    let mut app = App::new(vec![station("A")], None);
    let next = app.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    assert_eq!(app.player.active(), Some(0));
    assert_eq!(next, [Command::Refresh]);
    assert_eq!(*app.player.search(), Search::Idle);
}

#[test]
fn several_renderers_open_the_picker() {
    let mut app = App::new(vec![station("A")], None);
    let next = app.on_msg(Msg::Scanned(Ok(vec![
        renderer("A", "u1"),
        renderer("B", "u2"),
    ])));
    assert!(next.is_empty());
    assert!(matches!(app.overlay, Overlay::Picker(_)) && app.player.active().is_none());
    app.on_key(key(KeyCode::Down));
    let next = app.on_key(key(KeyCode::Enter));
    assert_eq!(app.player.active(), Some(1));
    assert_eq!(app.overlay, Overlay::None);
    assert_eq!(next, [Command::Refresh]);
}

fn last_station(name: &str) -> SavedStation {
    SavedStation {
        name: name.to_string(),
        url: station(name).url,
        state: SavedState::Playing,
    }
}

/// An app with a renderer, which was told to start `name` when the renderer is first heard.
fn app_that_starts(name: &str) -> App {
    let mut app = App::new(
        vec![station("Jazz"), station("Rock"), station("Jazz Live")],
        None,
    )
    .with_saved_station(Some(last_station(name)), true);
    app.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    app
}

fn status(state: TransportState) -> Msg {
    Msg::Status {
        uuid: "u1".to_string(),
        result: Ok(Playing {
            state: state.clone(),
            ..Playing::default()
        }),
    }
}

#[test]
fn the_station_that_was_started_last_starts_when_the_renderer_is_first_heard_from() {
    let mut app = app_that_starts("Rock");
    let commands = app.on_msg(status(TransportState::Stopped));
    assert_eq!(commands, [Command::AutoPlay(station("Rock"))]);
    // the top block says it loads, and the list has it selected
    assert_eq!(app.player.starting_name(), Some("Rock"));
    assert_eq!(app.list.selected, 1);
    // only once: the next state does not start it again
    assert!(app.on_msg(status(TransportState::Stopped)).is_empty());
}

#[test]
fn a_note_about_a_start_that_is_tried_again_keeps_the_station_loading() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Down));
    app.on_key(key(KeyCode::Enter));
    assert_eq!(app.player.starting_name(), Some("Rock"));
    let next = app.on_msg(Msg::Retrying {
        station: "Rock".to_string(),
    });
    assert!(next.is_empty());
    assert_eq!(app.player.starting_name(), Some("Rock"), "still loading");
    let notice = app.notice.as_ref().unwrap();
    assert!(!notice.error && notice.text.contains("trying again"));
}

#[test]
fn a_manual_start_is_not_an_automatic_one() {
    // only the start at launch is retried; Enter starts once and says so when it fails
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Down));
    assert_eq!(
        app.on_key(key(KeyCode::Enter)),
        [Command::Play(station("Rock"))]
    );
    let mut app = app_that_starts("Rock");
    assert_eq!(
        app.on_msg(status(TransportState::Stopped)),
        [Command::AutoPlay(station("Rock"))]
    );
    assert_eq!(
        app.player.starting_name(),
        Some("Rock"),
        "it shows loading meanwhile"
    );
}

#[test]
fn nothing_is_started_when_the_renderer_is_playing_something() {
    for state in [TransportState::Playing, TransportState::Transitioning] {
        let mut app = app_that_starts("Rock");
        assert!(app.on_msg(status(state.clone())).is_empty(), "{state}");
        assert!(app.player.starting_name().is_none());
        let notice = app.notice.as_ref().unwrap();
        assert!(notice.text.contains("Not starting Rock"), "{}", notice.text);
    }
    // and not later either, when it stops: the chance was at the start
    let mut app = app_that_starts("Rock");
    app.on_msg(status(TransportState::Playing));
    assert!(app.on_msg(status(TransportState::Stopped)).is_empty());
}

#[test]
fn a_station_that_is_not_in_the_playlist_any_more_is_not_started() {
    let mut app =
        App::new(vec![station("Jazz")], None).with_saved_station(Some(last_station("Gone")), true);
    app.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    assert!(app.on_msg(status(TransportState::Stopped)).is_empty());
    assert!(app.player.starting_name().is_none());
}

#[test]
fn without_autoplay_the_last_station_is_not_started() {
    let mut app = App::new(vec![station("Jazz"), station("Rock")], None)
        .with_saved_station(Some(last_station("Rock")), false);
    app.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    assert!(app.on_msg(status(TransportState::Stopped)).is_empty());
}

#[test]
fn the_filter_does_not_hide_the_station_that_starts() {
    let mut app = App::new(vec![station("Jazz"), station("Rock")], None)
        .with_saved_station(Some(last_station("Rock")), true);
    app.list.filter = "jazz".to_string();
    app.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    app.on_msg(status(TransportState::Stopped));
    assert_eq!(app.list.filter, "");
    assert_eq!(
        app.selected_station().map(|s| s.name.as_str()),
        Some("Rock")
    );
}

#[test]
fn a_status_of_another_renderer_does_not_start_the_station() {
    let mut app = app_that_starts("Rock");
    let other = Msg::Status {
        uuid: "someone-else".to_string(),
        result: Ok(Playing::default()),
    };
    assert!(app.on_msg(other).is_empty());
    // still waiting for the real renderer
    assert_eq!(
        app.on_msg(status(TransportState::Stopped)),
        [Command::AutoPlay(station("Rock"))]
    );
}

#[test]
fn a_station_that_started_is_to_be_saved_once() {
    let mut app = app_with_renderer();
    assert_eq!(app.player.station_to_save(), None, "nothing started yet");
    *app.player.last_started_mut() = Some(station("Rock").url);
    let saved = app
        .player
        .station_to_save()
        .expect("the station that started");
    assert_eq!(
        (saved.name.as_str(), saved.url.as_str()),
        ("Rock", "http://example.org/Rock")
    );
    assert_eq!(
        app.player.station_to_save(),
        None,
        "saved: nothing more to do"
    );
    // another one replaces it
    *app.player.last_started_mut() = Some(station("Jazz").url);
    assert_eq!(app.player.station_to_save().unwrap().name, "Jazz");
}

#[test]
fn the_station_the_file_already_says_is_not_written_again() {
    let mut app =
        App::new(vec![station("Rock")], None).with_saved_station(Some(last_station("Rock")), true);
    *app.player.last_started_mut() = Some(station("Rock").url);
    assert_eq!(app.player.station_to_save(), None);
}

fn saved(name: &str, uuid: &str) -> SavedRenderer {
    SavedRenderer {
        name: name.to_string(),
        uuid: uuid.to_string(),
        location: "http://192.0.2.5/desc.xml".to_string(),
    }
}

#[test]
fn a_saved_renderer_is_looked_for_at_its_address_before_any_search() {
    let app =
        App::new(vec![station("A")], None).with_saved_renderer(Some(saved("Living Room", "u1")));
    assert_eq!(
        *app.player.search(),
        Search::Connecting("Living Room".to_string())
    );
    assert_eq!(
        app.player.first_command(),
        Command::Connect(saved("Living Room", "u1"))
    );
    // nothing saved: search, as before
    let app = App::new(vec![station("A")], None).with_saved_renderer(None);
    assert_eq!(app.player.first_command(), Command::Scan);
}

#[test]
fn a_renderer_asked_for_on_the_command_line_wins_over_the_saved_one() {
    let app = App::new(vec![station("A")], Some("speaker".to_string()))
        .with_saved_renderer(Some(saved("Living Room", "u1")));
    assert_eq!(*app.player.search(), Search::Scanning);
    assert_eq!(app.player.first_command(), Command::Scan);
}

#[test]
fn the_saved_renderer_that_is_found_is_used_without_a_search_or_a_question() {
    let mut app =
        App::new(vec![station("A")], None).with_saved_renderer(Some(saved("Living Room", "u1")));
    let next = app.on_msg(Msg::Connected(Ok(Box::new(renderer("Living Room", "u1")))));
    assert_eq!(next, [Command::Refresh, Command::Scan]);
    assert_eq!(app.player.active(), Some(0));
    assert_eq!(app.overlay, Overlay::None);
    assert_eq!(*app.player.search(), Search::Merging);
    assert_eq!(app.player.active_renderer().unwrap().name, "Living Room");
}

#[test]
fn a_saved_renderer_that_is_not_found_leads_to_a_search() {
    let mut app =
        App::new(vec![station("A")], None).with_saved_renderer(Some(saved("Living Room", "u1")));
    let next = app.on_msg(Msg::Connected(Err(
        "the renderer did not answer".to_string()
    )));
    assert_eq!(next, [Command::Scan]);
    assert_eq!(*app.player.search(), Search::Scanning, "still searching");
    let notice = app.notice.as_ref().unwrap();
    assert!(notice.text.contains("Living Room") && notice.text.contains("searching"));
    // and the search then goes as it always did
    app.on_msg(Msg::Scanned(Ok(vec![renderer("Living Room", "u1")])));
    assert_eq!(app.player.active(), Some(0));
}

#[test]
fn the_renderer_in_use_is_to_be_saved_once_and_again_when_it_changes() {
    let mut app = App::new(vec![station("A")], None);
    assert_eq!(app.player.renderer_to_save(), None, "no renderer yet");
    app.on_msg(Msg::Scanned(Ok(vec![
        renderer("A", "u1"),
        renderer("B", "u2"),
    ])));
    assert_eq!(
        app.player.renderer_to_save(),
        None,
        "none chosen yet: the picker is open"
    );
    app.on_key(key(KeyCode::Down));
    app.on_key(key(KeyCode::Enter));
    let now = app.player.renderer_to_save().expect("the chosen renderer");
    assert_eq!((now.name.as_str(), now.uuid.as_str()), ("B", "u2"));
    assert_eq!(now.location, "http://192.0.2.5/desc.xml");
    assert_eq!(
        app.player.renderer_to_save(),
        None,
        "saved: nothing more to do"
    );

    // the same device at another address (a search finds it again): saved again
    let mut moved = renderer("B", "u2");
    moved.location = "http://192.0.2.77/desc.xml".to_string();
    app.on_msg(Msg::Scanned(Ok(vec![renderer("A", "u1"), moved])));
    let now = app.player.renderer_to_save().expect("the new address");
    assert_eq!(now.location, "http://192.0.2.77/desc.xml");
    assert_eq!(app.player.renderer_to_save(), None);
}

#[test]
fn what_the_file_already_says_is_not_written_again() {
    let mut app = App::new(vec![station("A")], None).with_saved_renderer(Some(saved("A", "u1")));
    app.on_msg(Msg::Connected(Ok(Box::new(renderer("A", "u1")))));
    assert_eq!(app.player.renderer_to_save(), None);
}

#[test]
fn the_device_hint_picks_a_renderer() {
    let mut app = App::new(vec![station("A")], Some("speaker".to_string()));
    app.on_msg(Msg::Scanned(Ok(vec![
        renderer("Living Room", "u1"),
        renderer("Speaker Mini", "u2"),
    ])));
    assert_eq!(app.player.active(), Some(1));
    assert_eq!(app.overlay, Overlay::None);
}

#[test]
fn enter_plays_the_selected_station() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Down));
    let commands = app.on_key(key(KeyCode::Enter));
    assert_eq!(commands, [Command::Play(station("Rock"))]);
}

#[test]
fn commands_need_a_renderer() {
    let mut app = App::new(vec![station("A")], None);
    *app.player.search_mut() = Search::Idle;
    assert!(app.on_key(key(KeyCode::Enter)).is_empty());
    assert!(app.notice.as_ref().unwrap().error);
    assert!(app.on_key(key(KeyCode::Char('p'))).is_empty());
}

#[test]
fn p_pauses_when_playing_and_resumes_otherwise() {
    let mut app = app_with_renderer();
    assert_eq!(app.on_key(key(KeyCode::Char('p'))), [Command::Resume]);
    *app.player.playback_mut() = Playback::Idle; // the resume is over
    *app.player.playing_mut() = Some(Playing {
        state: TransportState::Playing,
        ..Playing::default()
    });
    assert_eq!(app.on_key(key(KeyCode::Char('p'))), [Command::Pause]);
    // paused: p resumes
    *app.player.playing_mut() = Some(Playing {
        state: TransportState::Paused,
        ..Playing::default()
    });
    assert_eq!(app.on_key(key(KeyCode::Char('p'))), [Command::Resume]);
}

#[test]
fn the_space_bar_does_nothing() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Down));
    let selected = app.list.selected;
    // not while stopped, not while playing, and it never starts the highlighted station
    for state in [
        TransportState::Stopped,
        TransportState::Playing,
        TransportState::Paused,
    ] {
        *app.player.playing_mut() = Some(Playing {
            state: state.clone(),
            ..Playing::default()
        });
        assert!(app.on_key(key(KeyCode::Char(' '))).is_empty(), "{state}");
    }
    assert_eq!(app.list.selected, selected);
    assert!(!app.player.is_loading());
    assert!(app.notice.is_none());
}

#[test]
fn the_hint_for_p_follows_the_state() {
    let mut app = app_with_renderer();
    assert_eq!(
        app.player.pause_action(),
        PauseAction::Resume,
        "nothing plays yet"
    );
    for (state, hint) in [
        (TransportState::Playing, PauseAction::Pause),
        (TransportState::Paused, PauseAction::Resume),
        (TransportState::Stopped, PauseAction::Resume),
        (TransportState::Transitioning, PauseAction::Resume),
    ] {
        *app.player.playing_mut() = Some(Playing {
            state: state.clone(),
            ..Playing::default()
        });
        assert_eq!(app.player.pause_action(), hint, "{state}");
    }
}

#[test]
fn volume_mute_and_stop_keys() {
    let mut app = app_with_renderer();
    assert_eq!(app.on_key(key(KeyCode::Char('+'))), [Command::Volume(1)]);
    assert_eq!(app.on_key(key(KeyCode::Char('-'))), [Command::Volume(-1)]);
    assert_eq!(app.on_key(key(KeyCode::Char('s'))), [Command::Stop]);
    assert_eq!(app.on_key(key(KeyCode::Char('m'))), [Command::Mute(true)]);
    *app.player.playing_mut() = Some(Playing {
        muted: Some(true),
        ..Playing::default()
    });
    assert_eq!(app.on_key(key(KeyCode::Char('m'))), [Command::Mute(false)]);
}

#[test]
fn the_filter_narrows_the_list_and_escape_clears_it() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Char('/')));
    assert_eq!(app.overlay, Overlay::Filter);
    for c in "jazz".chars() {
        app.on_key(key(KeyCode::Char(c)));
    }
    assert_eq!(app.visible(), [0, 2]);
    app.on_key(key(KeyCode::Enter));
    assert_ne!(app.overlay, Overlay::Filter);
    app.on_key(key(KeyCode::Char('j')));
    assert_eq!(app.selected_station().unwrap().name, "Jazz Live");
    app.on_key(key(KeyCode::Esc));
    assert_eq!(app.visible().len(), 3);
}

#[test]
fn the_arrow_keys_move_through_the_list_while_searching() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Char('/')));
    assert_eq!(app.overlay, Overlay::Filter);
    app.on_key(key(KeyCode::Down));
    assert_eq!(app.list.selected, 1);
    assert_eq!(app.overlay, Overlay::Filter, "still searching");
    app.on_key(key(KeyCode::Down));
    app.on_key(key(KeyCode::Down));
    assert_eq!(app.list.selected, 2, "the end of the list holds");
    app.on_key(key(KeyCode::Up));
    assert_eq!(app.list.selected, 1);
    app.on_key(key(KeyCode::PageUp));
    assert_eq!(app.list.selected, 0, "the top of the list holds");
    assert_eq!(app.list.filter, "", "moving does not type anything");
}

#[test]
fn the_arrow_keys_move_within_the_matches_of_the_search() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Char('/')));
    for c in "jazz".chars() {
        app.on_key(key(KeyCode::Char(c)));
    }
    // two matches: Jazz and Jazz Live
    assert_eq!(app.selected_station().unwrap().name, "Jazz");
    app.on_key(key(KeyCode::Down));
    assert_eq!(app.selected_station().unwrap().name, "Jazz Live");
    app.on_key(key(KeyCode::Down));
    assert_eq!(
        app.selected_station().unwrap().name,
        "Jazz Live",
        "no more matches"
    );
    // the selected match is what Enter keeps and then plays
    app.on_key(key(KeyCode::Enter));
    assert_ne!(app.overlay, Overlay::Filter);
    assert_eq!(app.selected_station().unwrap().name, "Jazz Live");
    let commands = app.on_key(key(KeyCode::Enter));
    assert_eq!(commands, [Command::Play(station("Jazz Live"))]);
}

#[test]
fn typing_again_starts_from_the_top_of_the_new_matches() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Char('/')));
    app.on_key(key(KeyCode::Char('j')));
    app.on_key(key(KeyCode::Down));
    assert_eq!(app.list.selected, 1);
    app.on_key(key(KeyCode::Char('a')));
    assert_eq!(app.list.selected, 0);
}

#[test]
fn typing_in_the_filter_does_not_trigger_commands() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Char('/')));
    assert!(app.on_key(key(KeyCode::Char('s'))).is_empty());
    assert!(!app.should_quit);
    assert_eq!(app.list.filter, "s");
}

#[test]
fn the_selection_stays_in_range() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Up));
    assert_eq!(app.list.selected, 0);
    app.on_key(key(KeyCode::End));
    assert_eq!(app.list.selected, 2);
    app.on_key(key(KeyCode::PageDown));
    assert_eq!(app.list.selected, 2);
}

#[test]
fn status_of_another_renderer_is_ignored() {
    let mut app = app_with_renderer();
    let playing = Playing {
        state: TransportState::Playing,
        ..Playing::default()
    };
    app.on_msg(Msg::Status {
        uuid: "other".to_string(),
        result: Ok(playing.clone()),
    });
    assert!(app.player.playing().is_none());
    app.on_msg(Msg::Status {
        uuid: "u1".to_string(),
        result: Ok(playing.clone()),
    });
    assert_eq!(app.player.playing().cloned(), Some(playing));
}

#[test]
fn c_checks_the_selected_station_and_capital_c_all_of_them() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Down));
    let commands = app.on_key(key(KeyCode::Char('c')));
    assert_eq!(commands, [Command::Check(vec![(2, station("Rock"))])]);
    assert_eq!(app.player.checking(), Some((0, 1)));

    let mut app = app_with_renderer();
    let commands = app.on_key(key(KeyCode::Char('C')));
    let Command::Check(all) = &commands[0] else {
        panic!("expected a check");
    };
    assert_eq!(all.len(), 3);
    assert_eq!(all[2].0, 3, "the numbers are those of the playlist");
    assert_eq!(app.player.checking(), Some((0, 3)));
}

#[test]
fn the_selection_of_a_filtered_list_keeps_its_playlist_number() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Char('/')));
    for c in "live".chars() {
        app.on_key(key(KeyCode::Char(c)));
    }
    app.on_key(key(KeyCode::Enter));
    let commands = app.on_key(key(KeyCode::Char('c')));
    assert_eq!(commands, [Command::Check(vec![(3, station("Jazz Live"))])]);
}

#[test]
fn only_one_check_runs_at_a_time() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Char('C')));
    assert!(app.on_key(key(KeyCode::Char('c'))).is_empty());
    assert!(app.on_key(key(KeyCode::Char('C'))).is_empty());
    assert_eq!(
        app.player.checking(),
        Some((0, 3)),
        "the running check is not disturbed"
    );
}

#[test]
fn progress_and_the_result_of_a_check_update_the_screen() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Char('C')));
    app.on_msg(Msg::CheckProgress { done: 2, total: 3 });
    assert_eq!(app.player.checking(), Some((2, 3)));

    let jazz_url = station("Jazz").url;
    let next = app.on_msg(Msg::Checked {
        updates: vec![(
            jazz_url,
            vec![
                (
                    "tvg-desc".to_string(),
                    "24-bit/96 kHz | ~1000 kbps".to_string(),
                ),
                ("x-container".to_string(), "Ogg FLAC".to_string()),
                ("x-status".to_string(), "ok".to_string()),
            ],
        )],
        ok: 2,
        failed: 1,
        detail: None,
        saved: Ok(true),
    });
    assert_eq!(app.player.checking(), None);
    assert_eq!(
        app.player.stations()[0].container.as_deref(),
        Some("Ogg FLAC")
    );
    assert_eq!(
        app.player.stations()[0].description.as_deref(),
        Some("24-bit/96 kHz | ~1000 kbps")
    );
    let notice = app.notice.as_ref().unwrap();
    assert!(!notice.error);
    assert!(notice.text.contains("Checked 3: 2 ok, 1 not readable"));
    assert!(notice.text.contains("Playlist updated"));
    assert_eq!(next, [Command::Refresh]);
}

#[test]
fn a_playlist_that_cannot_be_saved_is_an_error_but_the_screen_is_still_updated() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Char('c')));
    app.on_msg(Msg::Checked {
        updates: vec![(
            station("Jazz").url,
            vec![("x-status".to_string(), "ok".to_string())],
        )],
        ok: 1,
        failed: 0,
        detail: None,
        saved: Err("permission denied".to_string()),
    });
    assert!(app.notice.as_ref().unwrap().error);
    assert!(
        app.notice
            .as_ref()
            .unwrap()
            .text
            .contains("permission denied")
    );
    assert_eq!(app.player.stations()[0].status.as_deref(), Some("ok"));
    app.on_key(key(KeyCode::Char('c')));
    assert!(
        app.player.checking().is_some(),
        "a new check can start after a failure"
    );
}

/// A check of Jazz that found an Ogg FLAC stream that names its songs.
fn checked_jazz() -> Checked {
    Checked {
        number: 1,
        station: station("Jazz"),
        result: Ok(streamer_core::stream::StreamInfo {
            url: station("Jazz").url,
            container: streamer_core::stream::Container::OggFlac,
            content_type: None,
            sample_rate: Some(96_000),
            channels: Some(2),
            bits_per_sample: Some(24),
            bitrate_kbps: None,
            track: Some(TrackInfo {
                artist: Some("A".to_string()),
                title: Some("B".to_string()),
                ..TrackInfo::default()
            }),
        }),
    }
}

#[test]
fn a_check_that_found_nothing_is_told_as_the_reason() {
    let checked = Checked {
        result: Err(streamer_core::stream::StreamError::Timeout),
        ..checked_jazz()
    };
    let line = streamer_core::check::summary(&checked);
    assert!(line.starts_with("Jazz: "), "{line}");
    assert!(!line.contains("song information"), "{line}");
}

#[test]
fn the_status_line_gives_what_a_check_of_one_station_found() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Char('c')));
    app.on_msg(Msg::Checked {
        updates: vec![],
        ok: 1,
        failed: 0,
        detail: Some(checked_jazz()),
        saved: Ok(true),
    });
    let notice = app.notice.as_ref().unwrap();
    assert_eq!(
        notice.text,
        "Jazz: 24-bit/96 kHz, Ogg FLAC, song information: yes (A – B). Playlist updated"
    );
    assert!(!notice.error);
}

#[test]
fn a_check_that_cannot_start_frees_the_keys() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Char('C')));
    app.on_msg(Msg::CheckFailed("no TLS".to_string()));
    assert_eq!(app.player.checking(), None);
    assert!(app.notice.as_ref().unwrap().error);
}

#[test]
fn pressing_enter_starts_the_loading_state_until_the_station_plays() {
    let mut app = app_with_renderer();
    assert!(!app.player.is_loading());
    app.on_key(key(KeyCode::Down));
    let commands = app.on_key(key(KeyCode::Enter));
    assert_eq!(commands, [Command::Play(station("Rock"))]);
    assert_eq!(app.player.starting_name(), Some("Rock"));
    assert!(app.player.is_loading());
    // the spinner advances only while loading
    app.tick_spinner();
    app.tick_spinner();
    assert_eq!(app.spinner_frame, 2);
}

#[test]
fn a_new_start_begins_the_spinner_at_the_first_frame() {
    let mut app = app_with_renderer();
    app.spinner_frame = 7;
    app.on_key(key(KeyCode::Enter));
    assert_eq!(app.spinner_frame, 0);
}

#[test]
fn loading_ends_when_the_station_plays_fails_or_is_stopped() {
    for end in 0..3 {
        let mut app = app_with_renderer();
        app.on_key(key(KeyCode::Enter));
        assert!(app.player.is_loading());
        match end {
            0 => {
                // the playback is a real relay-less one made by the main loop; the message
                // for a failure and for a stop are enough to check here
                app.on_msg(failed("boom"));
            }
            1 => {
                app.on_msg(Msg::Stopped);
            }
            _ => {
                app.on_key(key(KeyCode::Esc));
                app.player.clear_playback();
            }
        }
        assert!(!app.player.is_loading(), "case {end}");
    }
}

#[test]
fn a_renderer_that_reports_loading_counts_as_loading() {
    let mut app = app_with_renderer();
    *app.player.playing_mut() = Some(Playing {
        state: TransportState::Transitioning,
        ..Playing::default()
    });
    assert!(app.player.is_loading());
    *app.player.playing_mut() = Some(Playing {
        state: TransportState::Playing,
        ..Playing::default()
    });
    assert!(!app.player.is_loading());
}

#[test]
fn enter_without_a_renderer_does_not_start_loading() {
    let mut app = App::new(vec![station("A")], None);
    *app.player.search_mut() = Search::Idle;
    app.on_key(key(KeyCode::Enter));
    assert!(!app.player.is_loading());
}

#[test]
fn p_to_resume_shows_resuming_until_it_is_done() {
    let mut app = app_with_renderer();
    *app.player.playing_mut() = Some(Playing {
        state: TransportState::Paused,
        ..Playing::default()
    });
    assert_eq!(app.on_key(key(KeyCode::Char('p'))), [Command::Resume]);
    assert!(app.player.is_resuming());
    assert!(app.player.is_loading(), "so that the spinner turns");
    assert!(
        app.player.starting_name().is_none(),
        "this is not a new station"
    );
    // the command is done: Resuming goes away
    app.on_msg(Msg::Done(Done::Resumed));
    assert!(!app.player.is_resuming() && !app.player.is_loading());
}

#[test]
fn p_to_pause_is_not_a_loading_state() {
    let mut app = app_with_renderer();
    *app.player.playing_mut() = Some(Playing {
        state: TransportState::Playing,
        ..Playing::default()
    });
    assert_eq!(app.on_key(key(KeyCode::Char('p'))), [Command::Pause]);
    assert!(!app.player.is_resuming() && !app.player.is_loading());
}

#[test]
fn a_failed_resume_ends_the_resuming_state() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Char('p')));
    assert!(app.player.is_resuming());
    app.on_msg(failed("no"));
    assert!(!app.player.is_resuming());
}

#[test]
fn nothing_resumes_without_a_renderer() {
    let mut app = App::new(vec![station("A")], None);
    *app.player.search_mut() = Search::Idle;
    assert!(app.on_key(key(KeyCode::Char('p'))).is_empty());
    assert!(!app.player.is_resuming());
}

#[test]
fn p_does_nothing_while_a_station_is_starting() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Enter));
    assert!(app.player.starting_name().is_some());
    assert!(app.on_key(key(KeyCode::Char('p'))).is_empty());
    assert!(!app.player.is_resuming());
}

/// An app whose renderer plays the station with this name.
fn playing_station(name: &str) -> App {
    let mut app = app_with_renderer();
    *app.player.playing_mut() = Some(Playing {
        state: TransportState::Playing,
        station_url: Some(station(name).url),
        ..Playing::default()
    });
    app
}

#[test]
fn enter_on_the_station_that_is_playing_does_nothing_and_says_so_on_the_status_line() {
    let mut app = playing_station("Jazz");
    // the selected row is Jazz
    assert_eq!(app.selected_station().unwrap().name, "Jazz");
    let commands = app.on_key(key(KeyCode::Enter));
    assert!(commands.is_empty(), "nothing is sent to the renderer");
    assert!(
        app.player.starting_name().is_none() && !app.player.is_loading(),
        "and nothing starts loading"
    );
    let notice = app.notice.as_ref().expect("the user is told");
    assert_eq!(notice.text, "Jazz is already playing");
    assert!(!notice.error, "it is information, not a failure");
    // the buffer and the relay of the playing station are left alone
    assert_eq!(app.player.playing().unwrap().state, TransportState::Playing);
}

#[test]
fn enter_on_another_station_loads_it_behind_the_one_that_plays() {
    let mut app = playing_station("Jazz");
    app.on_key(key(KeyCode::Down));
    let commands = app.on_key(key(KeyCode::Enter));
    assert_eq!(commands, [Command::Switch(station("Rock"))]);
    // the top block goes on showing what plays: nothing is "starting"
    assert!(app.player.starting_name().is_none() && !app.player.is_loading());
    assert_eq!(app.player.incoming().unwrap().name, "Rock");
    assert_eq!(app.player.playing().unwrap().state, TransportState::Playing);
}

#[test]
fn enter_on_a_station_that_is_loading_behind_says_so() {
    let mut app = playing_station("Jazz");
    app.on_key(key(KeyCode::Down));
    app.on_key(key(KeyCode::Enter));
    assert!(app.on_key(key(KeyCode::Enter)).is_empty());
    assert_eq!(
        app.notice.as_ref().unwrap().text,
        "Rock is already starting"
    );
}

#[test]
fn the_new_station_failing_leaves_the_one_that_plays_alone() {
    let mut app = playing_station("Jazz");
    app.on_key(key(KeyCode::Down));
    app.on_key(key(KeyCode::Enter));
    assert!(app.on_msg(switch_failed("Cannot start Rock")).is_empty());
    assert!(app.player.incoming().is_none());
    assert!(app.notice.as_ref().unwrap().error);
    assert_eq!(app.player.playing().unwrap().state, TransportState::Playing);
}

#[test]
fn stopping_ends_a_station_that_is_loading_behind() {
    let mut app = playing_station("Jazz");
    app.on_key(key(KeyCode::Down));
    app.on_key(key(KeyCode::Enter));
    app.on_msg(Msg::Stopped);
    assert!(app.player.incoming().is_none());
}

#[test]
fn enter_on_a_paused_or_stopped_station_starts_it_again() {
    for state in [
        TransportState::Paused,
        TransportState::Stopped,
        TransportState::NoMediaPresent,
    ] {
        let mut app = playing_station("Jazz");
        app.player.playing_mut().as_mut().unwrap().state = state.clone();
        let commands = app.on_key(key(KeyCode::Enter));
        assert_eq!(commands, [Command::Play(station("Jazz"))], "{state}");
    }
}

#[test]
fn enter_on_the_station_that_is_starting_or_resuming_does_nothing_either() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Enter));
    assert_eq!(app.player.starting_name(), Some("Jazz"));
    // pressed again while it loads
    assert!(app.on_key(key(KeyCode::Enter)).is_empty());
    assert_eq!(
        app.notice.as_ref().unwrap().text,
        "Jazz is already starting"
    );

    let mut app = playing_station("Jazz");
    app.player.playing_mut().as_mut().unwrap().state = TransportState::Paused;
    app.on_key(key(KeyCode::Char('p')));
    assert!(app.player.is_resuming());
    assert!(app.on_key(key(KeyCode::Enter)).is_empty());
    assert_eq!(
        app.notice.as_ref().unwrap().text,
        "Jazz is already resuming"
    );
}

#[test]
fn a_station_that_is_not_in_the_playlist_does_not_block_enter() {
    // the renderer plays something else (not a station of the list): no row matches
    let mut app = app_with_renderer();
    *app.player.playing_mut() = Some(Playing {
        state: TransportState::Playing,
        station_url: None,
        ..Playing::default()
    });
    assert_eq!(
        app.on_key(key(KeyCode::Enter)),
        [Command::Play(station("Jazz"))]
    );
}

#[test]
fn the_message_goes_away_with_the_next_key() {
    let mut app = playing_station("Jazz");
    app.on_key(key(KeyCode::Enter));
    assert!(app.notice.is_some());
    app.on_key(key(KeyCode::Down));
    assert!(app.notice.is_none());
}

#[test]
fn a_second_press_of_p_while_resuming_does_not_start_a_second_resume() {
    // seen in a log: two presses 2 seconds apart started the stream twice
    let mut app = playing_station("Jazz");
    app.player.playing_mut().as_mut().unwrap().state = TransportState::Paused;
    assert_eq!(app.on_key(key(KeyCode::Char('p'))), [Command::Resume]);
    assert!(app.player.is_resuming());
    assert!(app.on_key(key(KeyCode::Char('p'))).is_empty());
    assert!(app.on_key(key(KeyCode::Char('p'))).is_empty());
    assert!(app.player.is_resuming(), "the first resume goes on");
    // told on the status line, as information
    // (the notice goes away with the next key, so look at it right after a press)
    app.on_key(key(KeyCode::Char('p')));
    assert_eq!(app.notice.as_ref().unwrap().text, "Already resuming");
    assert!(!app.notice.as_ref().unwrap().error);
    // when it is done, p works again
    app.on_msg(Msg::Done(Done::Resumed));
    assert!(!app.player.is_resuming());
}

#[test]
fn starting_a_station_clears_the_song_of_the_old_one() {
    let mut app = playing_station("Jazz");
    app.player.playing_mut().as_mut().unwrap().state = TransportState::Stopped;
    *app.player.track_mut() = Some(TrackInfo {
        title: Some("Old Song".to_string()),
        ..TrackInfo::default()
    });
    app.on_key(key(KeyCode::Down));
    app.on_key(key(KeyCode::Enter));
    assert!(app.player.track().is_none());
}

#[test]
fn the_song_of_the_station_that_plays_stays_while_another_loads() {
    let mut app = playing_station("Jazz");
    *app.player.track_mut() = Some(TrackInfo {
        title: Some("Old Song".to_string()),
        ..TrackInfo::default()
    });
    app.on_key(key(KeyCode::Down));
    app.on_key(key(KeyCode::Enter));
    assert!(app.player.track().is_some());
}

/// A station's buffer that nothing fills.
fn a_live() -> Arc<Live> {
    Arc::new(Live::detached(LiveConfig::new(
        OutputFormat::HI_RES,
        std::time::Duration::from_secs(1),
    )))
}

/// A stream that is played to a renderer that is not there. It must stay alive.
async fn a_session() -> Arc<PcmSession> {
    Arc::new(PcmSession::detached(a_live()).await)
}

#[tokio::test]
async fn through_the_stream_what_the_renderer_reports_is_never_the_song() {
    let mut app = app_with_renderer();
    *app.player.session_mut() = Some(a_session().await);
    // the renderer says what it was told: the name of the stream, as a title
    *app.player.playing_mut() = Some(Playing {
        state: TransportState::Playing,
        track: Some(TrackInfo {
            title: Some("Cacofone".to_string()),
            ..TrackInfo::default()
        }),
        ..Playing::default()
    });
    // the station names no song: nothing is shown
    *app.player.track_mut() = None;
    assert!(
        app.player.current_track().is_none(),
        "the echo is not a song"
    );
    *app.player.track_mut() = Some(TrackInfo::default());
    assert!(app.player.current_track().is_none());
    // the stream has one: that is the song
    *app.player.track_mut() = Some(TrackInfo {
        title: Some("Hold Me Now".to_string()),
        ..TrackInfo::default()
    });
    assert_eq!(
        app.player.current_track().unwrap().title.as_deref(),
        Some("Hold Me Now")
    );
}

#[test]
fn the_buffer_is_taken_as_soon_as_the_station_loads() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Enter));
    assert!(app.player.starting_name().is_some() && !is_loading_buffer(&app));
    let next = app.on_msg(Msg::Loading(a_live()));
    assert!(next.is_empty());
    assert!(
        is_loading_buffer(&app),
        "so its buffer can be shown at once"
    );
    assert!(
        app.player.is_loading() && app.player.starting_name().is_some(),
        "and it is still starting"
    );
}

#[tokio::test]
async fn starting_another_station_drops_the_session_of_the_old_one() {
    let mut app = app_with_renderer();
    *app.player.session_mut() = Some(a_session().await);
    app.on_key(key(KeyCode::Down));
    app.on_key(key(KeyCode::Enter));
    assert!(app.player.session().is_none());
    assert!(app.player.buffer().is_none());
}

#[test]
fn a_station_that_fails_to_start_leaves_no_buffer() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Enter));
    app.on_msg(Msg::Loading(a_live()));
    app.on_msg(failed("the renderer would not play"));
    assert!(app.player.starting_name().is_none());
    assert!(!is_loading_buffer(&app));
}

#[tokio::test]
async fn another_failure_does_not_take_the_stream_of_a_station_that_plays() {
    let mut app = app_with_renderer();
    *app.player.session_mut() = Some(a_session().await);
    // nothing is starting: a failed volume change, say
    app.on_msg(failed("cannot set the volume"));
    assert!(app.player.session().is_some());
}

#[test]
fn a_start_that_replaces_a_loading_one_makes_its_own_buffer_the_main_one() {
    let mut app = playing_station("Jazz");
    app.on_key(key(KeyCode::Down));
    assert_eq!(
        app.on_key(key(KeyCode::Enter)),
        [Command::Switch(station("Rock"))]
    );
    // the renderer stopped playing meanwhile: another station is chosen
    app.player.playing_mut().as_mut().unwrap().state = TransportState::Transitioning;
    app.on_key(key(KeyCode::Down));
    let commands = app.on_key(key(KeyCode::Enter));
    assert_eq!(commands, [Command::Play(station("Jazz Live"))]);
    assert!(
        app.player.incoming().is_none(),
        "nothing loads behind any more"
    );
    app.on_msg(Msg::Loading(a_live()));
    assert!(is_loading_buffer(&app), "its buffer is the main one");
}

#[test]
fn the_buffer_that_arrives_while_loading_behind_is_the_new_ones() {
    let mut app = playing_station("Jazz");
    app.on_key(key(KeyCode::Down));
    app.on_key(key(KeyCode::Enter));
    app.on_msg(Msg::Loading(a_live()));
    assert!(app.player.incoming().unwrap().live.is_some());
    assert!(!is_loading_buffer(&app), "the playing one is not replaced");
}

fn switched(heard_in: std::time::Duration) -> Msg {
    Msg::Switched {
        station: "Rock".to_string(),
        station_url: station("Rock").url,
        heard_at: std::time::Instant::now() + heard_in,
        lag: heard_in,
        lag_samples: 5,
    }
}

/// An app that plays Jazz and has been asked for Rock.
fn tuning() -> App {
    let mut app = playing_station("Jazz");
    app.player.stations_mut().push(station("Rock"));
    app.on_key(key(KeyCode::Down));
    app.on_key(key(KeyCode::Enter));
    app
}

#[test]
fn renderers_found_after_a_direct_connection_are_added_and_the_active_one_stays() {
    let mut app = App::new(vec![station("A")], None);
    app.on_msg(Msg::Connected(Ok(Box::new(renderer("Living Room", "u1")))));
    assert_eq!(app.player.renderers().len(), 1);
    let next = app.on_msg(Msg::Scanned(Ok(vec![
        renderer("Speaker", "u2"),
        renderer("Living Room", "u1"),
    ])));
    assert!(next.is_empty());
    assert_eq!(
        app.player.renderers().len(),
        2,
        "the speaker is not listed twice"
    );
    assert_eq!(app.player.active(), Some(0));
    assert_eq!(app.player.active_renderer().unwrap().uuid, "u1");
    // a search that finds nothing, or fails, takes nothing away
    *app.player.search_mut() = Search::Merging;
    app.on_msg(Msg::Scanned(Err("no network".to_string())));
    assert_eq!(app.player.renderers().len(), 2);
    assert!(app.notice.is_none() || !app.notice.as_ref().unwrap().error);
}

#[test]
fn d_opens_the_list_and_searches_again_in_the_background() {
    let mut app = App::new(vec![station("A")], None);
    app.on_msg(Msg::Connected(Ok(Box::new(renderer("Living Room", "u1")))));
    app.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u2")])));
    assert!(!app.player.is_searching());
    let commands = app.on_key(key(KeyCode::Char('d')));
    assert!(
        matches!(app.overlay, Overlay::Picker(_)),
        "the known renderers are listed at once"
    );
    assert_eq!(app.player.renderers().len(), 2);
    assert_eq!(commands, [Command::Scan]);
    assert!(app.player.is_searching());
    // a second press while it runs does not start another
    app.on_key(key(KeyCode::Esc));
    assert!(app.on_key(key(KeyCode::Char('d'))).is_empty());
    // what it finds is added to the open list
    app.on_msg(Msg::Scanned(Ok(vec![renderer("Kitchen", "u3")])));
    assert_eq!(app.player.renderers().len(), 3);
}

#[test]
fn the_renderers_are_looked_for_again_now_and_then_without_losing_any() {
    let mut app = App::new(vec![station("A")], None);
    app.on_msg(Msg::Connected(Ok(Box::new(renderer("Living Room", "u1")))));
    app.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u2")])));
    assert!(!app.player.background_scan_due(), "not yet: one just ran");
    *app.player.last_scan_mut() -= std::time::Duration::from_secs(61);
    assert!(app.player.background_scan_due());
    assert!(!app.player.background_scan_due(), "one runs: not another");
    // this time the speaker does not answer: it stays known
    app.on_msg(Msg::Scanned(Ok(vec![])));
    assert_eq!(app.player.renderers().len(), 2);
}

#[test]
fn a_renderer_found_at_another_address_is_known_by_the_new_one() {
    let mut app = App::new(vec![station("A")], None);
    app.on_msg(Msg::Connected(Ok(Box::new(renderer("Living Room", "u1")))));
    app.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u2")])));
    let mut moved = renderer("Speaker", "u2");
    moved.address = "192.168.0.99".to_string();
    *app.player.search_mut() = Search::Merging;
    app.on_msg(Msg::Scanned(Ok(vec![moved])));
    assert_eq!(app.player.renderers()[1].address, "192.168.0.99");
    assert_eq!(app.player.renderers().len(), 2);
}

#[tokio::test]
async fn a_station_given_to_the_renderer_as_it_is_ends_the_stream_of_ours() {
    let mut app = tuning();
    *app.player.session_mut() = Some(a_session().await);
    app.on_msg(Msg::PlayingDirect {
        station: "Rock".to_string(),
        station_url: station("Rock").url,
    });
    assert!(app.player.session().is_none());
    assert!(app.player.incoming().is_none() && app.player.plays_in().is_none());
    assert_eq!(
        app.player.last_started(),
        Some(station("Rock").url.as_str())
    );
}

#[test]
fn the_whole_block_stays_the_old_station_until_the_new_one_is_heard() {
    let mut app = tuning();
    app.on_msg(switched(std::time::Duration::from_secs(60)));
    assert!(
        app.player.plays_in().is_some() && app.player.incoming().is_some(),
        "not yet"
    );
    assert!(!app.player.is_tuning(), "the stream has gone over already");
    assert!(app.player.plays_in().unwrap() > std::time::Duration::from_secs(50));
    assert_ne!(
        app.player.last_started(),
        Some(station("Rock").url.as_str())
    );
    // the time has come: the whole block changes at once
    let Playback::Switching(switch) = app.player.playback_mut() else {
        panic!("a station is loading behind");
    };
    switch.handover.as_mut().unwrap().at -= std::time::Duration::from_secs(120);
    app.tick_spinner();
    assert!(app.player.incoming().is_none() && app.player.plays_in().is_none());
    assert_eq!(
        app.player.last_started(),
        Some(station("Rock").url.as_str())
    );
    assert!(
        *app.player.refresh_wanted_mut(),
        "the renderer is read again at once"
    );
}

#[test]
fn a_time_that_has_passed_shows_the_new_station_at_once() {
    let mut app = tuning();
    app.on_msg(Msg::Switched {
        station: "Rock".to_string(),
        station_url: station("Rock").url,
        heard_at: std::time::Instant::now() - std::time::Duration::from_secs(1),
        lag: std::time::Duration::ZERO,
        lag_samples: 0,
    });
    assert!(app.player.plays_in().is_none() && app.player.incoming().is_none());
    assert_eq!(
        app.player.last_started(),
        Some(station("Rock").url.as_str())
    );
}

#[tokio::test]
async fn the_renderers_constant_address_never_brings_the_old_station_back() {
    let mut app = tuning();
    *app.player.session_mut() = Some(a_session().await);
    app.on_msg(switched(std::time::Duration::ZERO));
    // the renderer reports the same address of the stream whatever is heard
    app.on_msg(status_of(
        TransportState::Playing,
        "http://h:1/stream.wav",
        40,
    ));
    let shown = app.player.playing().unwrap();
    assert_eq!(shown.title.as_deref(), Some(station("Rock").name.as_str()));
    assert_eq!(
        shown.station_url.as_deref(),
        Some(station("Rock").url.as_str())
    );
}

#[test]
fn esc_gives_up_the_station_that_loads_and_the_old_one_goes_on() {
    let mut app = tuning();
    assert!(app.player.is_tuning());
    let commands = app.on_key(key(KeyCode::Esc));
    assert_eq!(commands, [Command::CancelSwitch]);
    assert!(app.player.incoming().is_none());
    assert_ne!(
        app.player.last_started(),
        Some(station("Rock").url.as_str())
    );
    assert!(!app.notice.as_ref().unwrap().error);
    // with nothing loading, Esc is for the filter again
    assert!(app.on_key(key(KeyCode::Esc)).is_empty());
}

#[test]
fn enter_on_the_station_that_loads_goes_over_without_waiting_for_its_buffer() {
    let mut app = tuning();
    let live = a_live();
    app.on_msg(Msg::Loading(Arc::clone(&live)));
    let commands = app.on_key(key(KeyCode::Enter));
    assert!(commands.is_empty());
    assert!(app.player.is_tuning());
    assert!(
        app.notice.as_ref().unwrap().text.contains("Going over"),
        "{:?}",
        app.notice
    );
}

#[test]
fn enter_on_a_third_station_starts_loading_that_one_instead() {
    let mut app = tuning();
    app.on_key(key(KeyCode::Down));
    let commands = app.on_key(key(KeyCode::Enter));
    assert_eq!(commands, [Command::Switch(station("Jazz Live"))]);
    assert_eq!(
        app.player.incoming().unwrap().name,
        station("Jazz Live").name
    );
}

#[test]
fn enter_while_the_stream_goes_over_is_asked_to_wait() {
    let mut app = tuning();
    app.on_msg(switched(std::time::Duration::from_secs(60)));
    app.on_key(key(KeyCode::Down));
    assert!(app.on_key(key(KeyCode::Enter)).is_empty());
    assert!(app.player.plays_in().is_some());
}

#[test]
fn pause_and_stop_still_act_while_a_station_loads_or_goes_over() {
    let mut app = tuning();
    assert_eq!(app.on_key(key(KeyCode::Char('p'))), [Command::Pause]);
    assert_eq!(app.on_key(key(KeyCode::Char('s'))), [Command::Stop]);
    app.on_msg(switched(std::time::Duration::from_secs(60)));
    assert_eq!(app.on_key(key(KeyCode::Char('s'))), [Command::Stop]);
}

fn status_of(state: TransportState, uri: &str, volume: u8) -> Msg {
    Msg::Status {
        uuid: "u1".to_string(),
        result: Ok(Playing {
            state: state.clone(),
            uri: Some(uri.to_string()),
            volume: Some(volume),
            ..Playing::default()
        }),
    }
}

#[test]
fn what_the_renderer_reports_does_not_change_the_top_block_while_a_station_loads_behind() {
    let mut app = playing_station("Jazz");
    app.player.playing_mut().as_mut().unwrap().quality = Some(Quality::parse("16-bit/44.1 kHz"));
    app.on_key(key(KeyCode::Down));
    app.on_key(key(KeyCode::Enter));
    // the renderer already reports the new address, which is not known yet, and a state
    // in between
    app.on_msg(status_of(
        TransportState::Transitioning,
        "http://192.0.2.1:1/new.flac",
        40,
    ));
    let shown = app.player.playing().unwrap();
    assert_eq!(shown.state, TransportState::Playing);
    assert_eq!(
        shown.quality.as_ref().map(|q| q.to_string()).as_deref(),
        Some("16-bit/44.1 kHz")
    );
    assert!(
        shown.station_url.is_some(),
        "the station that plays is still marked"
    );
    assert_eq!(shown.volume, Some(40), "the volume is still read");
    // when the station that loaded is given up, the renderer is shown as it is again
    app.on_msg(switch_failed("no"));
    app.on_msg(status_of(
        TransportState::Stopped,
        "http://192.0.2.1:1/new.flac",
        40,
    ));
    assert_eq!(app.player.playing().unwrap().state, TransportState::Stopped);
}

#[test]
fn a_renderer_that_stops_while_a_station_loads_behind_is_an_error() {
    for state in [TransportState::Stopped, TransportState::NoMediaPresent] {
        let mut app = playing_station("Jazz");
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        app.on_msg(status_of(state.clone(), "http://192.0.2.1:1/x.flac", 40));
        assert!(app.notice.as_ref().unwrap().error, "{state}");
        assert!(app.player.incoming().is_some(), "the switch goes on");
        assert_eq!(app.player.playing().unwrap().state, TransportState::Playing);
        app.on_msg(switch_failed("no"));
        assert!(app.player.incoming().is_none());
    }
}

#[test]
fn the_song_comes_from_the_relay_or_else_from_what_the_renderer_reports() {
    let mut app = app_with_renderer();
    assert!(app.player.current_track().is_none());
    *app.player.playing_mut() = Some(Playing {
        state: TransportState::Playing,
        track: Some(TrackInfo {
            title: Some("Reported".to_string()),
            ..TrackInfo::default()
        }),
        ..Playing::default()
    });
    assert_eq!(
        app.player.current_track().unwrap().title.as_deref(),
        Some("Reported")
    );
    *app.player.track_mut() = Some(TrackInfo {
        title: Some("From the relay".to_string()),
        ..TrackInfo::default()
    });
    assert_eq!(
        app.player.current_track().unwrap().title.as_deref(),
        Some("From the relay")
    );
    // a song with nothing in it is none
    *app.player.track_mut() = Some(TrackInfo::default());
    assert_eq!(
        app.player.current_track().unwrap().title.as_deref(),
        Some("Reported")
    );
}

#[test]
fn the_help_box_opens_and_closes_and_takes_every_other_key() {
    for open in ['h', '?'] {
        let mut app = app_with_renderer();
        let selected = app.list.selected;
        assert!(app.on_key(key(KeyCode::Char(open))).is_empty());
        assert_eq!(app.overlay, Overlay::Help);
        assert_eq!(app.list.selected, selected);
        for close in [KeyCode::Char('h'), KeyCode::Char('?'), KeyCode::Esc] {
            app.overlay = Overlay::Help;
            assert!(app.on_key(key(close)).is_empty());
            assert_ne!(app.overlay, Overlay::Help, "{close:?}");
        }
    }
    // nothing happens behind the box
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Char('h')));
    for code in [
        KeyCode::Char('p'),
        KeyCode::Char('s'),
        KeyCode::Char('+'),
        KeyCode::Char('d'),
        KeyCode::Char('/'),
        KeyCode::Char('j'),
        KeyCode::Enter,
    ] {
        assert!(app.on_key(key(code)).is_empty(), "{code:?}");
    }
    assert_eq!(app.overlay, Overlay::Help);
    assert_eq!(app.overlay, Overlay::Help);
    assert_eq!(app.list.selected, 0);
    // but it can be quit
    app.on_key(key(KeyCode::Char('q')));
    assert!(app.should_quit);
    let mut app = app_with_renderer();
    app.overlay = Overlay::Help;
    app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(app.should_quit);
}

#[test]
fn h_is_typed_into_the_filter_and_does_nothing_in_the_picker() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Char('/')));
    app.on_key(key(KeyCode::Char('h')));
    assert_ne!(app.overlay, Overlay::Help);
    assert_eq!(app.list.filter, "h");
    let mut app = app_with_renderer();
    app.overlay = Overlay::Picker(0);
    app.on_key(key(KeyCode::Char('h')));
    assert_ne!(app.overlay, Overlay::Help);
}

#[test]
fn a_station_chosen_while_another_input_plays_starts_afresh() {
    // the renderer plays its optical input: nothing of ours, so nothing loads behind it
    let mut app = app_with_renderer();
    *app.player.playing_mut() = Some(Playing {
        state: TransportState::Playing,
        uri: Some("http://127.0.0.1:8015/analoginput/analog/analog/0/opticalin1".to_string()),
        ..Playing::default()
    });
    let commands = app.on_key(key(KeyCode::Enter));
    assert!(
        matches!(commands.as_slice(), [Command::Play(_)]),
        "{commands:?}"
    );
    assert!(app.player.incoming().is_none());
    assert!(app.player.starting_name().is_some());
}

#[test]
fn the_saved_station_is_not_started_on_a_renderer_that_has_something_else_loaded() {
    let saved = |state, uri: &str| {
        let mut app = app_with_renderer();
        *app.player.autostart_mut() = Some((station("Jazz").url, SavedState::Playing));
        let playing = Playing {
            state,
            uri: Some(uri.to_string()),
            ..Playing::default()
        };
        let commands = app.on_msg(Msg::Status {
            uuid: "u1".to_string(),
            result: Ok(playing),
        });
        (commands, app)
    };
    let optical = "http://127.0.0.1:8015/analoginput/analog/analog/0/opticalin1";
    for state in [
        TransportState::Playing,
        TransportState::Paused,
        TransportState::Stopped,
    ] {
        let (commands, app) = saved(state.clone(), optical);
        assert!(commands.is_empty(), "{state}");
        assert!(app.player.starting_name().is_none(), "{state}");
    }
    // what was left by this program, or by a station of the list, is ours
    let (commands, _) = saved(
        TransportState::Stopped,
        "http://192.168.0.121:49173/stream.wav",
    );
    assert_eq!(commands.len(), 1);
    let (commands, _) = saved(TransportState::Stopped, &station("Rock").url);
    assert_eq!(commands.len(), 1);
    // nothing loaded: free
    let (commands, _) = saved(TransportState::NoMediaPresent, optical);
    assert_eq!(commands.len(), 1);
}

#[test]
fn quitting() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Char('q')));
    assert!(app.should_quit);
    let mut app = app_with_renderer();
    app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(app.should_quit);
}

#[test]
fn a_finished_command_refreshes_the_status() {
    let mut app = app_with_renderer();
    assert_eq!(app.on_msg(Msg::Done(Done::Paused)), [Command::Refresh]);
    assert!(!app.notice.as_ref().unwrap().error);
    assert!(app.on_msg(failed("boom")).is_empty());
    assert!(app.notice.as_ref().unwrap().error);
}

fn paused_station(name: &str) -> SavedStation {
    SavedStation {
        state: SavedState::Paused,
        ..last_station(name)
    }
}

#[test]
fn a_station_left_paused_is_shown_paused_and_not_started() {
    let mut app = App::new(vec![station("Jazz"), station("Rock")], None)
        .with_saved_station(Some(paused_station("Rock")), true);
    app.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    assert!(app.on_msg(status(TransportState::Stopped)).is_empty());
    assert_eq!(app.selected_station().unwrap().name, "Rock");
    let playing = app.player.playing().unwrap();
    assert_eq!(playing.state, TransportState::Paused);
    assert_eq!(playing.station_url, Some(station("Rock").url));
    assert!(app.player.starting_name().is_none());
    // the next status does not undo it
    app.on_msg(status(TransportState::Stopped));
    assert_eq!(app.player.playing().unwrap().state, TransportState::Paused);
    // nothing was started, so the file is left as it is
    assert_eq!(app.player.station_to_save(), None);
}

#[test]
fn the_resume_key_starts_a_station_that_was_left_paused() {
    let mut app = App::new(vec![station("Jazz"), station("Rock")], None)
        .with_saved_station(Some(paused_station("Rock")), true);
    app.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    app.on_msg(status(TransportState::Stopped));
    assert_eq!(
        app.on_key(key(KeyCode::Char('p'))),
        [Command::Play(station("Rock"))]
    );
    assert!(!matches!(app.player.playback(), Playback::Held(_)));
}

#[test]
fn a_station_left_stopped_is_selected_and_not_started() {
    let saved = SavedStation {
        state: SavedState::Stopped,
        ..last_station("Rock")
    };
    let mut app = App::new(vec![station("Jazz"), station("Rock")], None)
        .with_saved_station(Some(saved), true);
    app.on_msg(Msg::Scanned(Ok(vec![renderer("Speaker", "u1")])));
    assert!(app.on_msg(status(TransportState::Stopped)).is_empty());
    assert_eq!(app.selected_station().unwrap().name, "Rock");
    assert!(!matches!(app.player.playback(), Playback::Held(_)));
}

#[test]
fn pausing_what_was_started_here_is_remembered() {
    let mut app = app_with_renderer();
    *app.player.last_started_mut() = Some(station("Rock").url);
    assert_eq!(
        app.player.station_to_save().unwrap().state,
        SavedState::Playing
    );
    app.on_msg(Msg::Status {
        uuid: "u1".to_string(),
        result: Ok(Playing {
            state: TransportState::Paused,
            station_url: Some(station("Rock").url),
            ..Playing::default()
        }),
    });
    assert_eq!(
        app.player.station_to_save().unwrap().state,
        SavedState::Paused
    );
    assert_eq!(
        app.player.station_to_save(),
        None,
        "saved: nothing more to do"
    );
    app.on_msg(Msg::Stopped);
    assert_eq!(
        app.player.station_to_save().unwrap().state,
        SavedState::Stopped
    );
}

#[test]
fn a_notice_stays_for_reading_and_then_fades_away() {
    use std::time::Duration;
    let notice = Notice::new("Playing Fréquence 3 (Ogg FLAC is converted)", false);
    assert!((notice.strength_at(Duration::from_secs(2)) - 1.0).abs() < f32::EPSILON);
    assert_eq!(notice.strength_at(Duration::from_secs(60)), 0.0);
    let hold = hold_time(notice.text.chars().count(), false);
    let middle = notice.strength_at(hold + FADE / 2);
    assert!(middle > 0.4 && middle < 0.6, "{middle}");
    assert!(hold >= Duration::from_secs(4), "time to read it");
    // an error stays longer
    assert!(hold_time(40, true) > hold_time(40, false));
}

#[test]
fn a_buffer_that_arrives_after_its_station_was_given_up_is_dropped() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::Enter));
    app.on_msg(failed("boom"));
    assert!(matches!(app.player.playback(), Playback::Idle));
    app.on_msg(Msg::Loading(a_live()));
    assert!(!is_loading_buffer(&app));
    app.player.sync_meters();
    assert!(
        app.player.buffer().is_none(),
        "no buffer of a station that is not loading"
    );
}

#[test]
fn a_start_replaces_a_resume_and_only_one_of_them_is_going_on() {
    let mut app = playing_station("Jazz");
    app.player.playing_mut().as_mut().unwrap().state = TransportState::Paused;
    app.on_key(key(KeyCode::Char('p')));
    assert!(app.player.is_resuming());
    app.on_key(key(KeyCode::Down));
    app.on_key(key(KeyCode::Enter));
    assert_eq!(app.player.starting_name(), Some("Rock"));
    assert!(
        !app.player.is_resuming(),
        "the new station is what loads now"
    );
    // a command that is done does not end the start of a station
    app.on_msg(Msg::Done(Done::Paused));
    assert_eq!(app.player.starting_name(), Some("Rock"));
}

#[test]
fn choosing_another_renderer_gives_up_what_was_being_started() {
    let mut app = App::new(vec![station("A")], None);
    app.on_msg(Msg::Scanned(Ok(vec![
        renderer("A", "u1"),
        renderer("B", "u2"),
    ])));
    app.on_key(key(KeyCode::Enter)); // renderer A
    app.on_key(key(KeyCode::Enter)); // station A
    assert!(app.player.starting_name().is_some());
    app.on_key(key(KeyCode::Char('d')));
    app.on_key(key(KeyCode::Down));
    app.on_key(key(KeyCode::Enter));
    assert_eq!(app.player.active(), Some(1));
    assert!(matches!(app.player.playback(), Playback::Idle));
}

#[test]
fn the_screen_writes_the_words_for_what_a_command_did() {
    let said = |msg: Msg| {
        let mut app = app_with_renderer();
        app.on_msg(msg);
        let notice = app.notice.expect("something is said");
        (notice.text, notice.error)
    };
    let ok = |text: &str| (text.to_string(), false);
    let bad = |text: &str| (text.to_string(), true);
    assert_eq!(said(Msg::Done(Done::Paused)), ok("Paused"));
    assert_eq!(said(Msg::Done(Done::Resumed)), ok("Playing"));
    assert_eq!(said(Msg::Done(Done::Volume(42))), ok("Volume 42"));
    assert_eq!(said(Msg::Done(Done::Muted(true))), ok("Muted"));
    assert_eq!(said(Msg::Done(Done::Muted(false))), ok("Unmuted"));
    assert_eq!(
        said(Msg::Retrying {
            station: "Rock".to_string()
        }),
        ok("Rock did not start: trying again (the renderer may have been asleep)")
    );
    assert_eq!(
        said(Msg::Failed(Failure::NoVolumeControl)),
        bad("This renderer has no volume control")
    );
    for (action, words) in [
        (Action::Play, "Cannot start playback: no"),
        (Action::Pause, "Cannot pause: no"),
        (Action::Stop, "Cannot stop: no"),
        (Action::Volume, "Cannot change the volume: no"),
        (Action::Mute, "Cannot change mute: no"),
    ] {
        let failure = Failure::Failed {
            action,
            error: "no".to_string(),
        };
        assert_eq!(said(Msg::Failed(failure)), bad(words));
    }
    assert_eq!(
        said(Msg::SwitchFailed {
            station: "Rock".to_string(),
            failure: SwitchFailure::Station("timeout".to_string()),
        }),
        bad("Cannot start Rock: timeout. The station that was playing goes on")
    );
    assert_eq!(
        said(Msg::SwitchFailed {
            station: "Rock".to_string(),
            failure: SwitchFailure::Renderer("refused".to_string()),
        }),
        bad("Cannot start playback: refused")
    );
    assert_eq!(
        said(Msg::Status {
            uuid: "u1".to_string(),
            result: Err("timeout".to_string()),
        }),
        bad("Cannot read the state: timeout")
    );
}

#[test]
fn a_station_that_started_is_told_by_its_name() {
    let mut app = tuning();
    app.on_msg(switched(std::time::Duration::ZERO));
    assert_eq!(app.notice.as_ref().unwrap().text, "Playing Rock");
    let mut app = tuning();
    app.on_msg(switched(std::time::Duration::from_secs(60)));
    assert_eq!(app.notice.as_ref().unwrap().text, "Playing Rock");
}

#[test]
fn a_read_of_the_renderer_that_is_under_way_is_not_asked_for_again() {
    let mut app = app_with_renderer();
    assert_eq!(app.player.admit(vec![Command::Refresh]), [Command::Refresh]);
    assert!(
        app.player.admit(vec![Command::Refresh]).is_empty(),
        "under way"
    );
    // other commands are not held back by it
    assert_eq!(app.player.admit(vec![Command::Stop]), [Command::Stop]);
    // the answer frees it
    app.on_msg(status(TransportState::Stopped));
    assert_eq!(app.player.admit(vec![Command::Refresh]), [Command::Refresh]);
}

#[test]
fn a_station_that_went_over_by_itself_is_read_at_once_and_only_once() {
    let mut app = app_with_renderer();
    *app.player.refresh_wanted_mut() = true;
    assert_eq!(app.player.admit(Vec::new()), [Command::Refresh]);
    assert!(app.player.admit(Vec::new()).is_empty());
}

#[test]
fn only_what_the_user_does_takes_back_an_automatic_start() {
    let auto = Command::AutoPlay(station("Rock"));
    assert!(auto.is_automatic() && auto.replaces_automatic_start());
    assert!(Command::Switch(station("Rock")).is_automatic());
    for command in [
        Command::Play(station("Rock")),
        Command::Stop,
        Command::CancelSwitch,
    ] {
        assert!(command.replaces_automatic_start(), "{command:?}");
        assert!(!command.is_automatic(), "{command:?}");
    }
    for command in [
        Command::Pause,
        Command::Resume,
        Command::Refresh,
        Command::Scan,
    ] {
        assert!(!command.replaces_automatic_start(), "{command:?}");
    }
}

#[test]
fn the_renderer_and_the_station_in_use_are_written_to_the_configuration_file() {
    let path = std::env::temp_dir().join(format!(
        "streamer-tui-save-{}-{:?}.toml",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_file(&path);
    let mut app = app_with_renderer().with_config_path(Some(path.clone()));
    *app.player.last_started_mut() = Some(station("Rock").url);
    app.player.save_config();
    let config = streamer_core::config::Config::load(&path).unwrap();
    assert_eq!(config.renderer.unwrap().uuid, "u1");
    assert_eq!(config.station.unwrap().name, "Rock");
    assert!(app.notice.is_none());
    // nothing changed: nothing is written, and nothing is said
    std::fs::remove_file(&path).unwrap();
    app.player.save_config();
    assert!(!path.exists());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_configuration_file_that_cannot_be_written_is_an_error_on_the_status_line() {
    // a file is in the way of the folder
    let blocked = std::env::temp_dir().join(format!(
        "streamer-tui-blocked-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::write(&blocked, "").unwrap();
    let mut app = app_with_renderer().with_config_path(Some(blocked.join("config.toml")));
    app.player.save_config();
    app.show_events();
    let notice = app.notice.as_ref().expect("the user is told");
    assert!(
        notice.error && notice.text.contains("Could not save"),
        "{notice:?}"
    );
    let _ = std::fs::remove_file(&blocked);
}

#[test]
fn a_notice_that_has_faded_is_taken_off() {
    let mut app = App::new(Vec::new(), None);
    app.notice = Some(Notice::new("Paused", false));
    app.tick_spinner();
    assert!(app.notice.is_some());
    app.notice.as_mut().unwrap().shown -= std::time::Duration::from_secs(60);
    app.tick_spinner();
    assert!(app.notice.is_none());
}

#[test]
fn no_key_is_bound_twice_and_every_key_of_the_help_does_something() {
    use super::keys::BINDINGS;
    let mut seen = Vec::new();
    for binding in BINDINGS {
        for (code, _) in binding.keys {
            assert!(!seen.contains(code), "{code:?} is bound twice");
            seen.push(*code);
        }
        assert!(!binding.keys.is_empty());
    }
    // the keys the help box names are the keys that act
    let mut app = app_with_renderer();
    for code in [
        KeyCode::Char('p'),
        KeyCode::Char('s'),
        KeyCode::Char('+'),
        KeyCode::Char('m'),
        KeyCode::Char('d'),
        KeyCode::Char('r'),
        KeyCode::Char('c'),
        KeyCode::Char('C'),
        KeyCode::Char('/'),
        KeyCode::Char('h'),
    ] {
        let mut app = app_with_renderer();
        let before = (
            app.overlay,
            app.player.checking(),
            app.player.search().clone(),
        );
        let commands = app.on_key(key(code));
        let after = (
            app.overlay,
            app.player.checking(),
            app.player.search().clone(),
        );
        assert!(
            !commands.is_empty() || before != after,
            "{code:?} does nothing"
        );
    }
    app.on_key(key(KeyCode::Char('q')));
    assert!(app.should_quit);
}

#[test]
fn the_line_of_hints_follows_the_table_and_the_state() {
    let texts = |app: &App| -> Vec<String> {
        key_hints(app)
            .into_iter()
            .map(|(key, text)| format!("{key} {text}"))
            .collect()
    };
    let mut app = app_with_renderer();
    assert_eq!(
        texts(&app),
        [
            "Enter Play",
            "p Resume",
            "s Stop",
            "+/- Volume",
            "h Help",
            "q Quit"
        ]
    );
    *app.player.playing_mut() = Some(Playing {
        state: TransportState::Playing,
        ..Playing::default()
    });
    assert_eq!(texts(&app)[1], "p Pause");
    // while a station loads behind the one that plays, Esc gives it up
    let app = tuning();
    assert_eq!(texts(&app)[0], "Esc Cancel");
    // the lists that open over the screen have keys of their own
    let mut app = app_with_renderer();
    app.overlay = Overlay::Picker(0);
    assert_eq!(texts(&app), ["Up/Down Choose", "Enter Select", "Esc Close"]);
    app.overlay = Overlay::Filter;
    assert_eq!(
        texts(&app),
        ["Type Filter", "Up/Down Move", "Enter Keep", "Esc Clear"]
    );
}

#[test]
fn the_help_box_lists_the_keys_of_the_table_by_group() {
    let groups = help_groups("↑/↓");
    let headings: Vec<_> = groups.iter().map(|(heading, _)| *heading).collect();
    assert_eq!(headings, ["Playback", "Stations", "Renderer"]);
    assert_eq!(groups[0].1[0], ("Enter", "Play"));
    assert_eq!(groups[0].1[1], ("p", "Pause / Resume"));
    assert_eq!(
        groups[1].1[0],
        ("↑/↓", "Move"),
        "the arrows are the ones asked for"
    );
    assert_eq!(groups[2].1, [("d", "Choose device"), ("r", "Search again")]);
    assert_eq!(
        footer_rows(),
        [("q", "Quit"), ("h ? Esc", "Close this help")]
    );
}

#[test]
fn the_page_keys_and_the_home_and_end_keys_move_the_selection() {
    let mut app = app_with_renderer();
    app.on_key(key(KeyCode::End));
    assert_eq!(app.list.selected, 2);
    app.on_key(key(KeyCode::Home));
    assert_eq!(app.list.selected, 0);
    app.on_key(key(KeyCode::Char('G')));
    assert_eq!(app.list.selected, 2);
    app.on_key(key(KeyCode::Char('g')));
    assert_eq!(app.list.selected, 0);
    app.on_key(key(KeyCode::Char('j')));
    assert_eq!(app.list.selected, 1);
    app.on_key(key(KeyCode::Char('k')));
    assert_eq!(app.list.selected, 0);
}
