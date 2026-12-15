//! The words for what the player tells, as the page shows them under the controls.

use streamer_core::player::{
    Action, Already, Done, Event, Failure, Fault, PauseReason, SaveTarget, SwitchFailure,
};

/// What the page says about an event of the player, or `None` for one that is shown otherwise
/// than as a message.
pub(crate) fn event_text(event: &Event) -> Option<String> {
    let text = match event {
        Event::Playing { station } => format!("Playing {station}"),
        Event::Loading { station } => {
            format!("Loading {station}: what plays goes on until it is ready")
        }
        Event::SwitchCancelled => "Cancelled: the station that plays goes on".to_string(),
        Event::NotStarted { station } => {
            format!("Not starting {station}: the renderer is on something else")
        }
        Event::Held { station } => format!("{station} is paused: press Resume to play it"),
        Event::ChooseRenderer => "Several renderers were found: choose one".to_string(),
        Event::NoRenderers => "No renderers found: search again".to_string(),
        Event::StillSearching => "Still searching for renderers...".to_string(),
        Event::StillLookingFor { name } => format!("Still looking for {name}"),
        Event::NoRendererSelected => "Please select a speaker to play the station".to_string(),
        Event::SearchFailed(error) => format!("Search failed: {error}"),
        Event::SavedRendererMissing { name } => {
            format!("{name} was not at its saved address: searching...")
        }
        Event::ReadFailed(error) => format!("Cannot read the state: {error}"),
        Event::IdleWhileLoading(state) => {
            format!("The renderer reports {state} while a station is loading")
        }
        Event::Retrying { station } => {
            format!("{station} did not start: trying again (the renderer may have been asleep)")
        }
        Event::LowerQuality { station } => {
            format!(
                "The renderer would not play {station} at the best quality: trying 16-bit/44.1 kHz"
            )
        }
        Event::SwitchFailed { station, failure } => match failure {
            SwitchFailure::Station(error) => {
                format!("Cannot start {station}: {error}. The station that was playing goes on")
            }
            SwitchFailure::Renderer(error) => format!("Cannot start playback: {error}"),
        },
        Event::Done(done) => match done {
            Done::Paused => "Paused".to_string(),
            Done::Resumed => "Playing".to_string(),
            Done::Volume(level) => format!("Volume {level}"),
            Done::Muted(true) => "Muted".to_string(),
            Done::Muted(false) => "Unmuted".to_string(),
        },
        Event::Failed(failure) => match failure {
            Failure::NoVolumeControl => "This renderer has no volume control".to_string(),
            Failure::Failed { action, error } => {
                let what = match action {
                    Action::Play => "start playback",
                    Action::Pause => "pause",
                    Action::Stop => "stop",
                    Action::Volume => "change the volume",
                    Action::Mute => "change mute",
                };
                format!("Cannot {what}: {error}")
            }
            Failure::Unexpected => "Unexpected command".to_string(),
        },
        Event::Stopped => "Stopped".to_string(),
        Event::PausedBecause(reason) => match reason {
            PauseReason::User => "Paused".to_string(),
            PauseReason::StoppedOnSpeaker => "Paused: stopped on the speaker".to_string(),
            PauseReason::SomethingElse => "The speaker plays something else".to_string(),
            PauseReason::Refused(why) | PauseReason::SpeakerFailed(why) => {
                format!("Paused: {why}")
            }
            PauseReason::Gone(name) => format!("{name} is gone"),
        },
        Event::HoldExpired => "Stopped: no speaker played for 10 minutes".to_string(),
        Event::DirectPaused => "Paused: this speaker plays live again on resume".to_string(),
        Event::Slept => "Streamer was asleep: the station was stopped".to_string(),
        Event::SpeakerGone { speaker } => format!("{speaker} is gone"),
        Event::StationsRemoved { names } => {
            format!("Removed from the station list: {}", names.join(", "))
        }
        Event::AppliesAtNextPlay => "Applies at the next play".to_string(),
        Event::VolumeLocked { speaker } => {
            format!("{speaker} does not allow volume changes while it is stopped")
        }
        Event::StationFailed { station, error } => format!("{station} does not answer: {error}"),
        Event::SpeakerFailed { speaker, error } => format!("{speaker} did not answer: {error}"),
        Event::StreamRefused {
            speaker,
            station,
            error,
        } => format!("{speaker} cannot play {station}: {}", with_next_step(error)),
        Event::MoveFailed {
            speaker,
            fault,
            error,
        } => match fault {
            Fault::Speaker => format!("{speaker} did not answer: {error}"),
            Fault::Stream => format!(
                "{speaker} cannot play this station: {}",
                with_next_step(error)
            ),
        },
        Event::CheckFailed(error) => format!("Cannot check: {error}"),
        Event::Checked {
            ok,
            failed,
            detail,
            saved,
        } => {
            let counts = match (detail, failed) {
                (Some(detail), _) => streamer_core::check::summary(detail),
                (None, 0) => format!("Checked {ok}"),
                (None, _) => format!("Checked {}: {ok} ok, {failed} not readable", ok + failed),
            };
            match saved {
                Ok(true) => format!("{counts}. Playlist updated"),
                Ok(false) => format!("{counts}. Playlist was already up to date"),
                Err(error) => format!("{counts}, but the playlist was not saved: {error}"),
            }
        }
        Event::CheckRunning => "A check is already running".to_string(),
        Event::Already { station, state } => {
            let word = match state {
                Already::Starting => "starting",
                Already::Resuming => "resuming",
                Already::Playing => "playing",
            };
            format!("{station} is already {word}")
        }
        Event::GoingOverNow { station } => format!("Going over to {station} now"),
        Event::HandoverUnderway => "Going over to the new station: wait a moment".to_string(),
        Event::ChangeUnderway { station } => format!("Please wait, {station} is starting"),
        Event::AlreadyResuming => "Already resuming".to_string(),
        Event::SaveFailed { what, error } => match what {
            SaveTarget::Renderer => format!("Could not save the renderer: {error}"),
            SaveTarget::Station => format!("Could not save the station: {error}"),
        },
        // the station list shows it
        Event::Selected { .. } => return None,
    };
    Some(text)
}

/// The reason of a refused stream, with a next step when the reason does not name one already.
fn with_next_step(error: &str) -> String {
    if error.contains("quality") || error.contains("Relay") {
        error.to_string()
    } else {
        format!("{error}. Try another quality in the speaker settings")
    }
}

/// Whether the page shows what this event says somewhere else already (the state beside the
/// controls, the volume bar, the Next row, the speaker list), so that a message would only repeat
/// it. A small screen hides some of those, so the page still shows the message there.
pub(crate) fn is_echo(event: &Event) -> bool {
    matches!(
        event,
        Event::Playing { .. }
            | Event::Loading { .. }
            | Event::SwitchCancelled
            | Event::ChooseRenderer
            | Event::Held { .. }
            | Event::Done(_)
            | Event::Stopped
    )
}

/// Whether the event is the answer to a press of one interface (N1 to N4, N6): only that
/// interface shows it. A failure changes the shared state, and every interface shows it (M4).
pub(crate) fn is_press(event: &Event) -> bool {
    matches!(
        event,
        Event::NoRendererSelected
            | Event::StillLookingFor { .. }
            | Event::StillSearching
            | Event::ChangeUnderway { .. }
            | Event::GoingOverNow { .. }
            | Event::HandoverUnderway
            | Event::Already { .. }
            | Event::AlreadyResuming
            | Event::VolumeLocked { .. }
            | Event::AppliesAtNextPlay
            | Event::CheckRunning
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_page_shows_already_is_an_echo_and_a_failure_is_not() {
        assert!(is_echo(&Event::Loading {
            station: "Jazz".to_string()
        }));
        assert!(is_echo(&Event::Stopped));
        assert!(!is_echo(&Event::NoRendererSelected));
        assert!(!is_echo(&Event::Failed(
            streamer_core::player::Failure::NoVolumeControl
        )));
    }

    #[test]
    fn a_message_names_the_station() {
        let text = event_text(&Event::Playing {
            station: "Jazz".to_string(),
        });
        assert_eq!(text.as_deref(), Some("Playing Jazz"));
    }

    #[test]
    fn a_play_without_a_speaker_says_what_the_scenario_says() {
        // N1 and N4
        assert_eq!(
            event_text(&Event::NoRendererSelected).as_deref(),
            Some("Please select a speaker to play the station")
        );
        assert_eq!(
            event_text(&Event::StillLookingFor {
                name: "Kitchen".to_string()
            })
            .as_deref(),
            Some("Still looking for Kitchen")
        );
    }

    #[test]
    fn a_notice_about_a_press_is_for_one_interface_and_a_failure_for_all() {
        // M4
        assert!(is_press(&Event::NoRendererSelected));
        assert!(is_press(&Event::ChangeUnderway {
            station: "Jazz".to_string()
        }));
        assert!(!is_press(&Event::StationFailed {
            station: "Jazz".to_string(),
            error: "down".to_string()
        }));
        assert!(!is_press(&Event::PausedBecause(PauseReason::User)));
    }

    #[test]
    fn a_failure_names_the_speaker_and_a_next_step() {
        // B4b, E2, N5
        let text = event_text(&Event::StreamRefused {
            speaker: "Kitchen".to_string(),
            station: "Jazz".to_string(),
            error: "the renderer took the stream and would not play it".to_string(),
        })
        .unwrap();
        assert!(text.starts_with("Kitchen cannot play Jazz: "), "{text}");
        assert!(
            text.ends_with("Try another quality in the speaker settings"),
            "{text}"
        );
        // a reason that names a next step already is not given a second one
        let text = event_text(&Event::MoveFailed {
            speaker: "Kitchen".to_string(),
            fault: Fault::Stream,
            error: "Set the quality of this speaker to Auto".to_string(),
        })
        .unwrap();
        assert_eq!(text.matches("quality").count(), 1, "{text}");
        let text = event_text(&Event::MoveFailed {
            speaker: "Kitchen".to_string(),
            fault: Fault::Speaker,
            error: "no answer".to_string(),
        })
        .unwrap();
        assert_eq!(text, "Kitchen did not answer: no answer");
    }

    #[test]
    fn a_selection_is_no_message() {
        assert!(event_text(&Event::Selected { index: 2 }).is_none());
    }

    #[test]
    fn the_messages_speak_of_buttons_not_keys() {
        let text = event_text(&Event::NoRendererSelected).unwrap();
        assert!(!text.contains("press d"), "{text}");
    }

    fn s(text: &str) -> String {
        text.to_string()
    }

    #[test]
    fn every_event_has_its_words() {
        use streamer_core::player::SwitchFailure;
        use streamer_core::player::{
            Action, Already, Done, Failure, Fault, PauseReason, SaveTarget,
        };
        let cases: Vec<(Event, &str)> = vec![
            (
                Event::NotStarted { station: s("Jazz") },
                "Not starting Jazz: the renderer is on something else",
            ),
            (
                Event::Held { station: s("Jazz") },
                "Jazz is paused: press Resume to play it",
            ),
            (Event::NoRenderers, "No renderers found: search again"),
            (Event::StillSearching, "Still searching for renderers..."),
            (
                Event::StillLookingFor { name: s("Kitchen") },
                "Still looking for Kitchen",
            ),
            (
                Event::SearchFailed(s("no network")),
                "Search failed: no network",
            ),
            (
                Event::ReadFailed(s("timed out")),
                "Cannot read the state: timed out",
            ),
            (
                Event::Retrying { station: s("Jazz") },
                "Jazz did not start: trying again (the renderer may have been asleep)",
            ),
            (
                Event::SwitchFailed {
                    station: s("Jazz"),
                    failure: SwitchFailure::Station(s("down")),
                },
                "Cannot start Jazz: down. The station that was playing goes on",
            ),
            (
                Event::SwitchFailed {
                    station: s("Jazz"),
                    failure: SwitchFailure::Renderer(s("busy")),
                },
                "Cannot start playback: busy",
            ),
            (Event::Done(Done::Paused), "Paused"),
            (Event::Done(Done::Resumed), "Playing"),
            (Event::Done(Done::Volume(30)), "Volume 30"),
            (Event::Done(Done::Muted(true)), "Muted"),
            (Event::Done(Done::Muted(false)), "Unmuted"),
            (
                Event::Failed(Failure::NoVolumeControl),
                "This renderer has no volume control",
            ),
            (Event::Failed(Failure::Unexpected), "Unexpected command"),
            (
                Event::Failed(Failure::Failed {
                    action: Action::Pause,
                    error: s("x"),
                }),
                "Cannot pause: x",
            ),
            (
                Event::Failed(Failure::Failed {
                    action: Action::Mute,
                    error: s("x"),
                }),
                "Cannot change mute: x",
            ),
            (
                Event::PausedBecause(PauseReason::StoppedOnSpeaker),
                "Paused: stopped on the speaker",
            ),
            (
                Event::PausedBecause(PauseReason::SomethingElse),
                "The speaker plays something else",
            ),
            (
                Event::PausedBecause(PauseReason::Refused(s("no"))),
                "Paused: no",
            ),
            (
                Event::PausedBecause(PauseReason::Gone(s("Kitchen"))),
                "Kitchen is gone",
            ),
            (
                Event::HoldExpired,
                "Stopped: no speaker played for 10 minutes",
            ),
            (
                Event::DirectPaused,
                "Paused: this speaker plays live again on resume",
            ),
            (Event::Slept, "Streamer was asleep: the station was stopped"),
            (
                Event::StationsRemoved {
                    names: vec![s("A"), s("B")],
                },
                "Removed from the station list: A, B",
            ),
            (Event::AppliesAtNextPlay, "Applies at the next play"),
            (
                Event::VolumeLocked {
                    speaker: s("Kitchen"),
                },
                "Kitchen does not allow volume changes while it is stopped",
            ),
            (
                Event::StationFailed {
                    station: s("Jazz"),
                    error: s("404"),
                },
                "Jazz does not answer: 404",
            ),
            (
                Event::SpeakerFailed {
                    speaker: s("Kitchen"),
                    error: s("timeout"),
                },
                "Kitchen did not answer: timeout",
            ),
            (
                Event::StreamRefused {
                    speaker: s("Kitchen"),
                    station: s("Jazz"),
                    error: s("too much"),
                },
                "Kitchen cannot play Jazz: too much. Try another quality in the speaker settings",
            ),
            (
                Event::StreamRefused {
                    speaker: s("Kitchen"),
                    station: s("Jazz"),
                    error: s("Relay is off"),
                },
                "Kitchen cannot play Jazz: Relay is off",
            ),
            (
                Event::MoveFailed {
                    speaker: s("Kitchen"),
                    fault: Fault::Speaker,
                    error: s("x"),
                },
                "Kitchen did not answer: x",
            ),
            (
                Event::MoveFailed {
                    speaker: s("Kitchen"),
                    fault: Fault::Stream,
                    error: s("bad quality"),
                },
                "Kitchen cannot play this station: bad quality",
            ),
            (Event::CheckFailed(s("offline")), "Cannot check: offline"),
            (
                Event::Checked {
                    ok: 3,
                    failed: 0,
                    detail: None,
                    saved: Ok(true),
                },
                "Checked 3. Playlist updated",
            ),
            (
                Event::Checked {
                    ok: 3,
                    failed: 2,
                    detail: None,
                    saved: Ok(false),
                },
                "Checked 5: 3 ok, 2 not readable. Playlist was already up to date",
            ),
            (
                Event::Checked {
                    ok: 1,
                    failed: 0,
                    detail: None,
                    saved: Err(s("disk full")),
                },
                "Checked 1, but the playlist was not saved: disk full",
            ),
            (Event::CheckRunning, "A check is already running"),
            (
                Event::Already {
                    station: s("Jazz"),
                    state: Already::Starting,
                },
                "Jazz is already starting",
            ),
            (
                Event::Already {
                    station: s("Jazz"),
                    state: Already::Resuming,
                },
                "Jazz is already resuming",
            ),
            (
                Event::Already {
                    station: s("Jazz"),
                    state: Already::Playing,
                },
                "Jazz is already playing",
            ),
            (
                Event::GoingOverNow { station: s("Jazz") },
                "Going over to Jazz now",
            ),
            (
                Event::HandoverUnderway,
                "Going over to the new station: wait a moment",
            ),
            (
                Event::ChangeUnderway { station: s("Jazz") },
                "Please wait, Jazz is starting",
            ),
            (Event::AlreadyResuming, "Already resuming"),
            (
                Event::SaveFailed {
                    what: SaveTarget::Renderer,
                    error: s("x"),
                },
                "Could not save the renderer: x",
            ),
            (
                Event::SaveFailed {
                    what: SaveTarget::Station,
                    error: s("x"),
                },
                "Could not save the station: x",
            ),
        ];
        for (event, expected) in cases {
            assert_eq!(event_text(&event).as_deref(), Some(expected), "{event:?}");
        }
        // the station list shows a selection: no message
        assert_eq!(event_text(&Event::Selected { index: 0 }), None);
    }
}
