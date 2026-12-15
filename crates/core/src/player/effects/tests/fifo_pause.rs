//! The pause that keeps the buffer, the move of the stream and `HOLD`, with fake speakers.

use super::*;
use crate::limits::Limits;
use crate::player::{PauseReason, Player};

type Actions = Arc<std::sync::Mutex<Vec<String>>>;

fn limits() -> Limits {
    Limits {
        hold: Duration::from_secs(60),
        speaker_start: Duration::from_secs(8),
        ..Limits::default()
    }
}

/// `HOLD` shortened.
fn short_hold() -> Limits {
    Limits {
        hold: Duration::from_millis(400),
        ..limits()
    }
}

/// A speaker nothing answers at.
fn dead(mut renderer: Renderer, uuid: &str) -> Renderer {
    let service = crate::upnp::Service {
        service_type: "urn:schemas-upnp-org:service:AVTransport:1".to_string(),
        kind: crate::upnp::ServiceKind::AVTransport,
        version: 1,
        service_id: String::new(),
        scpd_url: "http://127.0.0.1:1/scpd".to_string(),
        control_url: "http://127.0.0.1:1/ctl".to_string(),
        event_sub_url: None,
    };
    renderer.transport = crate::upnp::AvTransport::new(&service, "127.0.0.1").unwrap();
    renderer.connection = None;
    renderer.uuid = uuid.to_string();
    renderer.name = uuid.to_string();
    renderer
}

struct Rig {
    player: Player,
    effects: Effects,
    pending: Vec<Command>,
}

impl Rig {
    async fn new(renderers: Vec<Renderer>) -> Rig {
        Rig::with(renderers, limits()).await
    }

    async fn with(renderers: Vec<Renderer>, limits: Limits) -> Rig {
        let station = served_station().await;
        let mut player = Player::new(vec![station], None).with_fifo_pause(limits);
        player.on_msg(Msg::Scanned(Ok(renderers)));
        player.take_events();
        *player.search_mut() = crate::player::Search::Idle;
        let effects = Effects::new(&player, PathBuf::new(), quick());
        Rig {
            player,
            effects,
            pending: Vec::new(),
        }
    }

    /// Runs commands, and what they answer, until `done` holds.
    async fn settle(&mut self, commands: Vec<Command>, done: impl Fn(&Player) -> bool) {
        self.pending = commands;
        for _ in 0..200 {
            self.effects
                .run(&mut self.player, std::mem::take(&mut self.pending));
            if done(&self.player) {
                return;
            }
            if let Ok(input) =
                tokio::time::timeout(Duration::from_millis(50), self.effects.next()).await
            {
                self.pending = self.effects.apply(&mut self.player, input);
            }
            self.player.tick();
        }
        panic!("not settled: {:?}", self.player.take_events());
    }

    async fn playing(&mut self) {
        let commands = self.player.play_index(0);
        self.settle(commands, |p| p.session().is_some() && p.is_playing())
            .await;
    }
}

fn did(actions: &Actions, name: &str) -> usize {
    actions
        .lock()
        .unwrap()
        .iter()
        .filter(|a| *a == name)
        .count()
}

#[tokio::test]
async fn pause_stops_the_speaker_at_once_and_play_gives_it_the_buffer_at_the_same_address() {
    let (renderer, actions) = fake_renderer("http://127.0.0.1:1/stream.wav").await;
    let mut rig = Rig::new(vec![renderer]).await;
    rig.player.choose_renderer(0);
    rig.playing().await;

    let commands = rig.player.pause_or_resume();
    rig.settle(commands, |_| true).await;
    assert_eq!(rig.player.pause_reason(), Some(&PauseReason::User));
    assert!(!rig.player.is_playing(), "the state is Paused");
    assert!(rig.player.session().unwrap().buffer().is_paused());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(did(&actions, "Pause"), 1, "{:?}", actions.lock().unwrap());
    let (stops, starts) = (did(&actions, "Stop"), did(&actions, "SetAVTransportURI"));

    let commands = rig.player.pause_or_resume();
    assert_eq!(commands, [Command::ResumeBuffered]);
    rig.settle(commands, |p| p.session().is_some() && p.is_playing())
        .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(did(&actions, "Stop") > stops && did(&actions, "SetAVTransportURI") > starts);
    assert!(!rig.player.session().unwrap().buffer().is_paused());
    let log = actions.lock().unwrap();
    let uris: Vec<_> = log.iter().filter(|a| a.starts_with("uri=")).collect();
    assert!(
        uris.len() >= 2 && uris.iter().all(|u| **u == *uris[0]),
        "{uris:?}"
    );
}

#[tokio::test]
async fn nothing_fed_for_hold_closes_the_station_and_stops() {
    let (renderer, actions) = fake_renderer("http://127.0.0.1:1/stream.wav").await;
    let mut rig = Rig::with(vec![renderer], short_hold()).await;
    rig.player.choose_renderer(0);
    rig.playing().await;
    let commands = rig.player.pause_or_resume();
    rig.settle(commands, |_| true).await;
    let stops = did(&actions, "Stop");

    tokio::time::sleep(short_hold().hold + Duration::from_millis(100)).await;
    rig.player.tick();
    assert!(rig.player.session().is_none(), "the station is closed");
    assert!(rig.player.kept_buffer().is_none(), "the buffer is dropped");
    assert!(rig.player.pause_reason().is_none());
    let commands = rig.player.admit(Vec::new());
    assert!(commands.contains(&Command::Stop), "{commands:?}");
    rig.settle(commands, |_| true).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(did(&actions, "Stop") > stops, "the speaker is stopped");
    // Play is a fresh start
    let commands = rig.player.pause_or_resume();
    assert!(
        matches!(commands.as_slice(), [Command::Play(_)]),
        "{commands:?}"
    );
}

#[tokio::test]
async fn loading_another_speaker_stops_the_old_one_and_moves_the_station() {
    let (a, actions_a) = fake_renderer("http://127.0.0.1:1/stream.wav").await;
    let (mut b, actions_b) = fake_renderer("http://127.0.0.1:1/stream.wav").await;
    b.uuid = "b".to_string();
    let mut rig = Rig::new(vec![a, b]).await;
    rig.player.choose_renderer(0);
    rig.playing().await;
    let old_buffer = rig.player.session().unwrap().buffer();
    let starts = did(&actions_b, "SetAVTransportURI");

    let commands = rig.player.choose_renderer(1);
    assert!(
        commands.contains(&Command::StopSpeaker("fake".to_string())),
        "{commands:?}"
    );
    assert!(commands.iter().any(|c| matches!(c, Command::MoveTo(_))));
    assert_eq!(rig.player.active_renderer().unwrap().uuid, "b");
    assert!(
        rig.player.starting_name().is_some(),
        "Buffering on the new speaker"
    );
    rig.settle(commands, |p| p.session().is_some() && p.is_playing())
        .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(did(&actions_a, "Stop") >= 1, "the old speaker is stopped");
    assert!(
        did(&actions_b, "SetAVTransportURI") > starts,
        "the new one is started"
    );
    // the same buffer goes on: the station connection was not restarted
    assert!(Arc::ptr_eq(
        &old_buffer,
        &rig.player.session().unwrap().buffer()
    ));
    assert!(!old_buffer.is_paused(), "fed again from its oldest block");
    assert!(rig.player.pause_reason().is_none());
}

#[tokio::test]
async fn a_speaker_that_cannot_play_the_moved_stream_leaves_paused_with_the_buffer_kept() {
    let (a, actions_a) = fake_renderer("http://127.0.0.1:1/stream.wav").await;
    let (b, _) = fake_renderer("http://127.0.0.1:1/stream.wav").await;
    let mut rig = Rig::new(vec![a, dead(b, "b")]).await;
    rig.player.choose_renderer(0);
    rig.playing().await;
    let starts = did(&actions_a, "SetAVTransportURI");

    let commands = rig.player.choose_renderer(1);
    rig.settle(commands, |p| p.pause_reason().is_some()).await;
    assert!(matches!(
        rig.player.pause_reason(),
        Some(PauseReason::SpeakerFailed(_))
    ));
    assert!(
        rig.player.active_renderer().is_none(),
        "R17: no longer active"
    );
    assert!(rig.player.kept_buffer().is_some(), "the buffer is kept");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        did(&actions_a, "SetAVTransportURI"),
        starts,
        "the old speaker is not restarted by itself"
    );

    // loading the old speaker moves the pause to it, and Play resumes from the buffer
    let commands = rig.player.choose_renderer(0);
    assert!(!commands.iter().any(|c| matches!(c, Command::MoveTo(_))));
    let commands = rig.player.pause_or_resume();
    assert!(
        matches!(commands.as_slice(), [Command::MoveTo(_)]),
        "{commands:?}"
    );
    rig.settle(commands, |p| p.session().is_some() && p.is_playing())
        .await;
    assert!(rig.player.pause_reason().is_none());
}

#[tokio::test]
async fn a_speaker_stopped_on_the_speaker_is_paused_and_play_resumes_from_the_buffer() {
    let (renderer, _) = fake_renderer("http://127.0.0.1:1/stream.wav").await;
    let mut rig = Rig::new(vec![renderer]).await;
    rig.player.choose_renderer(0);
    rig.playing().await;
    let stopped = || Msg::Status {
        uuid: "fake".to_string(),
        result: Ok(Playing {
            state: crate::upnp::TransportState::Stopped,
            ..Playing::default()
        }),
    };
    rig.player.on_msg(stopped());
    assert!(
        rig.player.pause_reason().is_none(),
        "one read is not enough"
    );
    rig.player.on_msg(stopped());
    assert_eq!(
        rig.player.pause_reason(),
        Some(&PauseReason::StoppedOnSpeaker)
    );
    assert!(!rig.player.is_playing());
    // nothing resumes by itself; Play does
    let commands = rig.player.pause_or_resume();
    assert_eq!(commands, [Command::ResumeBuffered]);
}

#[tokio::test]
async fn waking_from_sleep_stops_a_relayed_station_and_play_starts_afresh() {
    // E7-1
    let (renderer, actions) = fake_renderer("http://127.0.0.1:1/stream.wav").await;
    let mut rig = Rig::new(vec![renderer]).await;
    rig.player =
        std::mem::replace(&mut rig.player, Player::new(Vec::new(), None)).with_failure_lines();
    rig.player.choose_renderer(0);
    rig.playing().await;
    let stops = did(&actions, "Stop");

    let commands = rig.player.woke_up();
    assert!(commands.contains(&Command::Stop), "{commands:?}");
    rig.settle(commands, |_| true).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(did(&actions, "Stop") > stops, "the speaker is stopped");
    assert!(rig.player.active_renderer().is_some(), "the speaker stays");
    assert!(rig.player.pause_reason().is_none());
    let commands = rig.player.pause_or_resume();
    assert!(
        matches!(commands.as_slice(), [Command::Play(_)]),
        "{commands:?}"
    );
}
