//! The message under the lists: how long it stays, how it fades, and the words for what the
//! player tells.

use streamer_core::player::{Action, Already, Done, Event, Failure, SaveTarget, SwitchFailure};

use super::App;

/// A message under the lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Notice {
    pub text: String,
    pub error: bool,
    /// When it was put up: it fades away from there.
    pub shown: std::time::Instant,
}

/// How long a notice of `characters` stays at full strength: time to read it, longer for an error.
pub(super) fn hold_time(characters: usize, error: bool) -> std::time::Duration {
    let reading = std::time::Duration::from_millis(3000 + 45 * characters as u64);
    if error {
        reading + std::time::Duration::from_secs(4)
    } else {
        reading
    }
}

/// How long the fade itself takes.
pub(super) const FADE: std::time::Duration = std::time::Duration::from_millis(1500);

impl Notice {
    pub(crate) fn new(text: impl Into<String>, error: bool) -> Notice {
        Notice {
            text: text.into(),
            error,
            shown: std::time::Instant::now(),
        }
    }

    /// How strong the notice is after `age`: 1.0 while it is read, then down to 0.0, when it is
    /// gone.
    pub(crate) fn strength_at(&self, age: std::time::Duration) -> f32 {
        let hold = hold_time(self.text.chars().count(), self.error);
        match age.checked_sub(hold) {
            None => 1.0,
            Some(fading) if fading >= FADE => 0.0,
            Some(fading) => 1.0 - fading.as_secs_f32() / FADE.as_secs_f32(),
        }
    }

    /// How strong the notice is now.
    pub(crate) fn strength(&self) -> f32 {
        self.strength_at(self.shown.elapsed())
    }
}

/// What the status line says about an event of the player.
pub(super) fn event_text(event: &Event) -> String {
    match event {
        Event::Playing { station } => format!("Playing {station}"),
        Event::Loading { station } => {
            format!("Loading {station}: what plays goes on until it is ready")
        }
        Event::SwitchCancelled => "Cancelled: the station that plays goes on".to_string(),
        Event::NotStarted { station } => {
            format!("Not starting {station}: the renderer is on something else")
        }
        Event::Held { station } => format!("{station} is paused: press p to play it"),
        Event::NoRenderers => "No renderers found: press r to search again".to_string(),
        Event::StillSearching => "Still searching for renderers...".to_string(),
        Event::StillLookingFor { name } => format!("Still looking for {name}"),
        Event::NoRendererSelected => {
            "No renderer selected: press d to choose one, or r to search again".to_string()
        }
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
        Event::SwitchFailed { station, failure } => switch_failure_text(failure, station),
        Event::Done(done) => done_text(*done),
        Event::Failed(failure) => failure_text(failure),
        Event::Stopped => "Stopped".to_string(),
        // the pause that keeps the buffer is not used by this interface
        Event::PausedBecause(_)
        | Event::HoldExpired
        | Event::DirectPaused
        | Event::MoveFailed { .. } => "Paused".to_string(),
        Event::CheckFailed(error) => format!("Cannot check: {error}"),
        Event::Checked {
            ok,
            failed,
            detail,
            saved,
        } => {
            let counts = match (detail, failed) {
                // one station: what was found, so that the answer is on the screen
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
        Event::StreamRefused { station, error, .. } => {
            format!("The speaker cannot play {station}: {error}")
        }
        Event::ChangeUnderway { station } => format!("Please wait, {station} is starting"),
        Event::AlreadyResuming => "Already resuming".to_string(),
        Event::SaveFailed { what, error } => match what {
            SaveTarget::Renderer => format!("Could not save the renderer: {error}"),
            SaveTarget::Station => format!("Could not save the station: {error}"),
        },
        // shown otherwise than on the status line
        Event::ChooseRenderer | Event::Selected { .. } => String::new(),
    }
}

fn done_text(done: Done) -> String {
    match done {
        Done::Paused => "Paused".to_string(),
        Done::Resumed => "Playing".to_string(),
        Done::Volume(level) => format!("Volume {level}"),
        Done::Muted(true) => "Muted".to_string(),
        Done::Muted(false) => "Unmuted".to_string(),
    }
}

fn failure_text(failure: &Failure) -> String {
    match failure {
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
    }
}

fn switch_failure_text(failure: &SwitchFailure, station: &str) -> String {
    match failure {
        SwitchFailure::Station(error) => {
            format!("Cannot start {station}: {error}. The station that was playing goes on")
        }
        SwitchFailure::Renderer(error) => format!("Cannot start playback: {error}"),
    }
}

impl App {
    /// Puts an event of the player on the status line. The renderer that is idle while a station
    /// loads is told on every read: when the status line says so already, it is left as it is, so
    /// that it fades.
    pub(super) fn show_event(&mut self, event: &Event) {
        let text = event_text(event);
        let repeated = matches!(event, Event::IdleWhileLoading(_))
            && self.notice.as_ref().is_some_and(|n| n.text == text);
        if text.is_empty() || repeated {
            return;
        }
        self.notice = Some(Notice::new(text, event.is_problem()));
    }

    pub(crate) fn error(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice::new(text, true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use streamer_core::player::{Fault, PauseReason};

    fn s(text: &str) -> String {
        text.to_string()
    }

    #[test]
    fn every_event_has_its_words() {
        let cases: Vec<(Event, &str)> = vec![
            (
                Event::NotStarted { station: s("Jazz") },
                "Not starting Jazz: the renderer is on something else",
            ),
            (
                Event::Held { station: s("Jazz") },
                "Jazz is paused: press p to play it",
            ),
            (
                Event::NoRenderers,
                "No renderers found: press r to search again",
            ),
            (Event::StillSearching, "Still searching for renderers..."),
            (
                Event::StillLookingFor { name: s("Kitchen") },
                "Still looking for Kitchen",
            ),
            (
                Event::NoRendererSelected,
                "No renderer selected: press d to choose one, or r to search again",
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
                    action: Action::Play,
                    error: s("x"),
                }),
                "Cannot start playback: x",
            ),
            (
                Event::Failed(Failure::Failed {
                    action: Action::Volume,
                    error: s("x"),
                }),
                "Cannot change the volume: x",
            ),
            (Event::PausedBecause(PauseReason::User), "Paused"),
            (
                Event::MoveFailed {
                    speaker: s("k"),
                    fault: Fault::Speaker,
                    error: s("x"),
                },
                "Paused",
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
            (Event::Slept, "Streamer was asleep: the station was stopped"),
            (
                Event::SpeakerGone {
                    speaker: s("Kitchen"),
                },
                "Kitchen is gone",
            ),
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
                    error: s("no"),
                },
                "The speaker cannot play Jazz: no",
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
            // shown otherwise than on the status line
            (Event::ChooseRenderer, ""),
            (Event::Selected { index: 0 }, ""),
        ];
        for (event, expected) in cases {
            assert_eq!(event_text(&event), expected, "{event:?}");
        }
    }
}
