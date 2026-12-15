//! What the commands that go to a speaker say when it refuses them, or has no volume control.

use super::*;
use crate::upnp::{AvTransport, ControlError, LocalAnswer, LocalControl, RenderingControl};

/// A speaker that answers every action with a fault,
#[derive(Debug)]
struct Refuser;

impl LocalControl for Refuser {
    fn action<'a>(&'a self, _name: &'a str, _arguments: &'a str) -> LocalAnswer<'a> {
        Box::pin(async {
            Err(ControlError::Fault {
                code: 501,
                description: "Action Failed".into(),
            })
        })
    }
}

fn refusing(with_volume: bool) -> Renderer {
    let handler: Arc<dyn LocalControl> = Arc::new(Refuser);
    Renderer {
        name: "Kitchen".to_string(),
        model: None,
        uuid: "u1".to_string(),
        address: "127.0.0.1".to_string(),
        location: String::new(),
        transport: AvTransport::local(Arc::clone(&handler)),
        volume: with_volume.then(|| RenderingControl::local(handler)),
        connection: None,
        local: None,
    }
}

async fn run(command: Command, renderer: Renderer) -> Msg {
    execute(
        command,
        renderer,
        &[],
        Control { session: None },
        PcmOptions::default(),
    )
    .await
}

fn failure(msg: Msg) -> Failure {
    match msg {
        Msg::Failed(failure) => failure,
        other => panic!("a failure was expected, not {other:?}"),
    }
}

#[tokio::test]
async fn a_speaker_that_refuses_a_control_is_reported_with_what_was_asked() {
    for (command, expected) in [
        (Command::Pause, Action::Pause),
        (Command::Stop, Action::Stop),
        (Command::Volume(5), Action::Volume),
        (Command::Mute(true), Action::Mute),
    ] {
        match failure(run(command, refusing(true)).await) {
            Failure::Failed { action, .. } => assert_eq!(action, expected),
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test]
async fn a_speaker_without_volume_control_says_so() {
    for command in [Command::Volume(5), Command::Mute(false)] {
        assert!(matches!(
            failure(run(command, refusing(false)).await),
            Failure::NoVolumeControl
        ));
    }
}

#[tokio::test]
async fn a_speaker_that_cannot_be_read_gives_an_error_for_its_status() {
    match run(Command::Refresh, refusing(true)).await {
        Msg::Status { uuid, result } => {
            assert_eq!(uuid, "u1");
            assert!(result.is_err());
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_command_that_the_loop_handles_is_unexpected_here() {
    for command in [
        Command::Scan,
        Command::CancelSwitch,
        Command::ResumeBuffered,
    ] {
        assert!(matches!(
            failure(run(command, refusing(true)).await),
            Failure::Unexpected
        ));
    }
}

#[test]
fn a_failed_start_is_told_in_words_that_say_what_to_do() {
    use crate::formats::Quality;
    use crate::stream::StreamError;
    let say = |error: renderer::PlayError, quality| explain(&error, quality);
    assert!(say(StreamError::Timeout.into(), Quality::Auto).contains("the station did not start"));
    assert!(say(ControlError::Stuck.into(), Quality::Auto).contains("may be asleep"));
    let fixed = Quality::Fixed(crate::stream::pcm::OutputFormat::SAFE);
    assert!(
        say(ControlError::Refused.into(), fixed)
            .contains("Set the quality of this speaker to Auto")
    );
    assert!(
        say(ControlError::Refused.into(), Quality::Auto).contains("not even at 16-bit/44.1 kHz")
    );
    assert_eq!(
        say(renderer::PlayError::Unsupported("no".into()), Quality::Auto),
        "no"
    );
}

#[test]
fn who_is_at_fault_follows_the_kind_of_the_error() {
    use crate::stream::StreamError;
    assert_eq!(
        start_fault(&StreamError::Timeout.into()),
        StartFault::Station
    );
    assert_eq!(
        start_fault(&ControlError::Refused.into()),
        StartFault::Stream
    );
    assert_eq!(
        start_fault(&renderer::PlayError::Unsupported("x".into())),
        StartFault::Stream
    );
    assert_eq!(
        start_fault(&ControlError::Stuck.into()),
        StartFault::Speaker
    );
}

/// A speaker that refuses and a station that is down at once: the speaker failed first and
/// does not depend on the station, so the start is told as the speaker's, and tried again after
/// the speaker is waited for (the clock is paused, so the wait costs nothing).
#[tokio::test(start_paused = true)]
async fn a_speaker_failure_is_not_hidden_by_a_station_that_is_down() {
    let msg = run_play(unreachable_station()).await;
    match msg {
        Msg::StartFailed { station, fault, .. } => {
            assert_eq!(station, "Jazz FM");
            assert_eq!(fault, StartFault::Speaker);
        }
        other => panic!("{other:?}"),
    }
}

async fn run_play(station: Station) -> Msg {
    execute(
        Command::Play(station),
        refusing(true),
        &[],
        Control { session: None },
        quick(),
    )
    .await
}

/// A speaker that is at volume 30, not muted, and plays Jazz from the playlist.
#[derive(Debug)]
struct Obliging;

impl LocalControl for Obliging {
    fn action<'a>(&'a self, name: &'a str, _arguments: &'a str) -> LocalAnswer<'a> {
        Box::pin(async move {
            let inner = match name {
                "GetVolume" => "<CurrentVolume>30</CurrentVolume>",
                "GetMute" => "<CurrentMute>0</CurrentMute>",
                "GetTransportInfo" => "<CurrentTransportState>PLAYING</CurrentTransportState>",
                "GetPositionInfo" => {
                    "<TrackURI>http://example.org/Jazz</TrackURI><RelTime>0:00:10</RelTime>"
                }
                _ => "",
            };
            Ok(format!(
                "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><u:R xmlns:u=\"x\">{inner}</u:R></s:Body></s:Envelope>"
            )
            .into_bytes())
        })
    }
}

fn obliging() -> Renderer {
    let handler: Arc<dyn LocalControl> = Arc::new(Obliging);
    Renderer {
        transport: AvTransport::local(Arc::clone(&handler)),
        volume: Some(RenderingControl::local(handler)),
        ..refusing(false)
    }
}

#[tokio::test]
async fn a_speaker_that_takes_the_volume_and_the_mute_says_what_it_is_now() {
    assert!(matches!(
        run(Command::Volume(5), obliging()).await,
        Msg::Done(Done::Volume(_))
    ));
    assert!(matches!(
        run(Command::Mute(true), obliging()).await,
        Msg::Done(Done::Muted(true))
    ));
}

#[tokio::test]
async fn the_state_of_a_speaker_is_read_with_its_volume_and_the_station_it_plays() {
    let jazz = Station {
        name: "Jazz".to_string(),
        url: "http://example.org/Jazz".to_string(),
        ..Station::default()
    };
    let msg = execute(
        Command::Refresh,
        obliging(),
        &[jazz],
        Control { session: None },
        PcmOptions::default(),
    )
    .await;
    let Msg::Status {
        result: Ok(playing),
        ..
    } = msg
    else {
        panic!("a state was expected, not {msg:?}");
    };
    assert!(playing.state.is_playing());
    assert_eq!(playing.volume, Some(30));
    assert_eq!(
        playing.station_url.as_deref(),
        Some("http://example.org/Jazz")
    );
}

fn jazz(url: &str) -> Station {
    Station {
        name: "Jazz".to_string(),
        url: url.to_string(),
        ..Station::default()
    }
}

fn direct(renderer: &Renderer) -> FormatCaps {
    let caps = FormatCaps::new();
    caps.set_playback(&renderer.uuid, Playback::Direct);
    caps
}

#[tokio::test]
async fn a_move_to_a_direct_speaker_gives_it_the_address_and_a_refusal_is_the_stream_s_fault() {
    let station = jazz("http://example.org/jazz");
    let limits = crate::limits::Limits::default();
    let ours = obliging();
    let msg = move_stream(
        &ours,
        &station,
        None,
        PcmOptions::default(),
        &direct(&ours),
        limits,
    )
    .await;
    assert!(matches!(msg, Msg::PlayingDirect { .. }), "{msg:?}");
    let refusing = refusing(true);
    let msg = move_stream(
        &refusing,
        &station,
        None,
        PcmOptions::default(),
        &direct(&refusing),
        limits,
    )
    .await;
    assert!(
        matches!(
            msg,
            Msg::MoveFailed {
                fault: Fault::Stream,
                ..
            }
        ),
        "{msg:?}"
    );
}

#[tokio::test]
async fn a_move_without_the_kept_buffer_says_the_buffer_is_gone() {
    let station = jazz("http://example.org/jazz");
    let msg = move_stream(
        &obliging(),
        &station,
        None,
        PcmOptions::default(),
        &FormatCaps::new(),
        crate::limits::Limits::default(),
    )
    .await;
    assert!(
        matches!(&msg, Msg::MoveFailed { error, .. } if error == "the buffer of the station is gone"),
        "{msg:?}"
    );
}

#[tokio::test]
async fn a_direct_speaker_that_cannot_play_an_https_station_is_told_why_and_what_to_set() {
    let station = jazz("https://example.org/jazz");
    let refusing = refusing(true);
    let (events, _kept) = tokio::sync::mpsc::unbounded_channel();
    let result = start_station(
        &refusing,
        &station,
        &PcmOptions::default(),
        &direct(&refusing),
        None,
        &events,
        Budget::start(),
    )
    .await;
    let error = result.unwrap_err().to_string();
    assert!(error.contains("is set to Direct"), "{error}");
    assert!(
        error.contains("Many speakers cannot play an https address"),
        "{error}"
    );
    assert!(error.contains("Set Playback to Relay"), "{error}");
}

#[tokio::test]
async fn a_resume_that_the_speaker_refuses_is_a_failed_play() {
    let msg = resume(&refusing(true), &[], None).await;
    assert!(matches!(
        failure(msg),
        Failure::Failed {
            action: Action::Play,
            ..
        }
    ));
}
