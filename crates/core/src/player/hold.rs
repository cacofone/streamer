//! The pause that keeps the buffer (P2, P3, R13), the move of the stream to another speaker
//! (B4, B4a, B4b, R12) and the limit of how long nothing is fed (`HOLD`). All of it is on only
//! with [`Player::with_fifo_pause`]; the terminal interface keeps the UPnP pause.

use std::sync::Arc;
use std::time::Instant;

use crate::config::SavedState;
use crate::limits::Limits;
use crate::stream::live::Live;
use crate::upnp::TransportState;

use super::{Command, Done, Event, Playback, Player, Playing};

/// Why the state is Paused (R13).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PauseReason {
    /// The user paused.
    User,
    /// The speaker was stopped on the speaker itself (K3).
    StoppedOnSpeaker,
    /// Something else was started on the speaker (K4).
    SomethingElse,
    /// The speaker refuses this stream (E2, B4b).
    Refused(String),
    /// The speaker did not answer when the stream was moved to it (E3, B4b).
    SpeakerFailed(String),
    /// The speaker went away (K1): its name.
    Gone(String),
}

/// Which side failed when a stream could not be moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The speaker did not answer: a speaker failure (E3).
    Speaker,
    /// The speaker works but refuses this stream (E2).
    Stream,
}

impl Player {
    /// Turns on the pause that keeps the buffer, the move of the stream when another speaker is
    /// loaded and the limits `limits`: pause feeds the speaker silence and no UPnP Pause is sent;
    /// resume plays from the oldest block that is left; a speaker that stops being fed leaves the
    /// state Paused with the buffer kept for `HOLD`.
    pub fn with_fifo_pause(mut self, limits: Limits) -> Player {
        self.switches.fifo_pause = true;
        self.limits = limits;
        self
    }

    /// Whether [`Player::with_fifo_pause`] is on.
    pub fn fifo_pause(&self) -> bool {
        self.switches.fifo_pause
    }

    /// The limits in use.
    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// Why the state is Paused, when it is (only with [`Player::with_fifo_pause`]).
    pub fn pause_reason(&self) -> Option<&PauseReason> {
        self.hold.pause.as_ref()
    }

    /// The address of the station that was started last: what a kept buffer is of, even when no
    /// speaker is active any more.
    pub fn last_started_url(&self) -> Option<&str> {
        self.last_started.as_deref()
    }

    /// The buffer that is kept while no speaker is fed from it.
    pub fn kept_buffer(&self) -> Option<Arc<Live>> {
        self.hold.kept.clone()
    }

    /// Whether the buffer is held for a speaker (paused, or being moved).
    pub fn is_held(&self) -> bool {
        self.hold.since.is_some()
    }

    pub(super) fn clear_hold(&mut self) {
        self.hold.pause = None;
        self.hold.kept = None;
        self.hold.since = None;
        self.hold.unfed_reads = 0;
        self.stream.moving = false;
    }

    /// The speaker is not fed from now on: Paused, and the buffer is kept for `HOLD`.
    pub(super) fn enter_pause(&mut self, reason: PauseReason) {
        self.hold.since.get_or_insert_with(Instant::now);
        self.station_state = crate::config::SavedState::Paused;
        self.stream.moving = false;
        if let Some(p) = self.playing.as_mut() {
            p.state = TransportState::Paused;
        }
        self.hold.pause = Some(reason.clone());
        self.emit(Event::PausedBecause(reason));
    }

    /// The pause button while playing.
    pub(super) fn pause_feeding(&mut self) -> Option<Vec<Command>> {
        if self.hold.pause.is_some()
            || !self.is_playing()
            || !matches!(self.playback, Playback::Idle)
        {
            return None;
        }
        if let Some(session) = &self.stream.session {
            session.pause_feed();
            self.enter_pause(PauseReason::User);
            return Some(vec![Command::Refresh]);
        }
        if self.stream.direct {
            // no buffer: pause is stop, and resume plays live
            self.emit(Event::DirectPaused);
            return Some(vec![Command::Stop]);
        }
        None
    }

    /// The play button while paused (P3).
    pub(super) fn resume_paused(&mut self) -> Vec<Command> {
        let Some(reason) = self.hold.pause.clone() else {
            return Vec::new();
        };
        // the station stopped sending while paused and what was kept is used up: a fresh start (P2a)
        if let Some(session) = &self.stream.session {
            let status = session.status();
            if status.buffered.is_zero()
                && status.silent_for.is_some()
                && let Some(station) = self.stopped_station()
            {
                self.stream.session = None;
                self.stream.buffer = None;
                self.clear_hold();
                return vec![self.start(station)];
            }
        }
        if let Some(session) = &self.stream.session {
            if reason == PauseReason::User && session.is_connected() {
                // the speaker holds the connection: it is fed from the oldest block that is left
                session.resume_feed();
                self.clear_hold();
                self.station_state = crate::config::SavedState::Playing;
                if let Some(p) = self.playing.as_mut() {
                    p.state = TransportState::Playing;
                }
                self.emit(Event::Done(Done::Resumed));
                return vec![Command::Refresh];
            }
            self.playback = Playback::Resuming;
            return vec![Command::ResumeBuffered];
        }
        let Some(station) = self.stopped_station() else {
            self.clear_hold();
            return Vec::new();
        };
        match self.hold.kept.clone() {
            Some(live) => {
                self.stream.moving = true;
                self.playback = Playback::Starting {
                    name: station.name.clone(),
                    loading: Some(live),
                };
                vec![Command::MoveTo(station)]
            }
            None => {
                self.clear_hold();
                vec![self.start(station)]
            }
        }
    }

    /// Another speaker is loaded (R12). `None` when nothing is to be moved: only the active
    /// speaker changes.
    pub(super) fn move_to_speaker(&mut self, index: usize) -> Option<Vec<Command>> {
        let old = self.active_renderer().map(|r| r.uuid.clone());
        self.renderers.get(index)?;
        let stop_old = || old.clone().map(Command::StopSpeaker);
        if let Some(session) = self.stream.session.clone() {
            let live = session.buffer();
            if self.hold.pause.is_none() && self.is_playing() {
                // B4: the old speaker is stopped at once, the buffer goes on filling as in a
                // pause, and the station resumes on the new speaker from its oldest block
                let station = self.stopped_station()?;
                live.pause();
                self.hold.kept = Some(Arc::clone(&live));
                self.stream.session = None;
                self.hold.since = Some(Instant::now());
                self.stream.moving = true;
                self.switch_active(index);
                self.playback = Playback::Starting {
                    name: station.name.clone(),
                    loading: Some(live),
                };
                let mut commands: Vec<Command> = stop_old().into_iter().collect();
                commands.push(Command::MoveTo(station));
                return Some(commands);
            }
            if self.hold.pause.is_some() {
                // B4a: the pause moves; the new speaker is not asked to play before Play
                self.hold.kept = Some(live);
                self.stream.session = None;
                self.switch_active(index);
                let mut commands: Vec<Command> = stop_old().into_iter().collect();
                commands.push(Command::Refresh);
                return Some(commands);
            }
        }
        if self.stream.direct && self.is_playing() && self.hold.pause.is_none() {
            // the old speaker had no buffer: the new one is a fresh start (P1)
            let station = self.stopped_station()?;
            self.stream.direct = false;
            self.switch_active(index);
            let mut commands: Vec<Command> = stop_old().into_iter().collect();
            commands.push(self.start(station));
            return Some(commands);
        }
        None
    }

    fn switch_active(&mut self, index: usize) {
        self.active = Some(index);
        self.playing = None;
        self.stream.buffer = None;
        self.stream.track = None;
        self.hold.read_failing_since = None;
    }

    /// The stream could not be moved to the speaker (B4b): Paused, the buffer kept.
    pub(super) fn on_move_failed(&mut self, fault: Fault, error: String) -> Vec<Command> {
        if matches!(self.playback, Playback::Starting { .. }) {
            self.playback = Playback::Idle;
        }
        let speaker = self
            .active_renderer()
            .map(|r| r.name.clone())
            .unwrap_or_default();
        let reason = match fault {
            Fault::Speaker => {
                // a speaker failure empties the speaker line (R17)
                self.mark_active_not_found();
                self.active = None;
                self.playing = None;
                PauseReason::SpeakerFailed(error.clone())
            }
            Fault::Stream => PauseReason::Refused(error.clone()),
        };
        self.enter_pause(reason);
        self.emit(Event::MoveFailed {
            speaker,
            fault,
            error,
        });
        Vec::new()
    }

    /// The speaker stopped being fed for a reason of its own (R13, K3, K4): read from what it
    /// reports. `playing` is what it says now; `self.playing` still what it said before.
    pub(super) fn detect_unfed(&mut self, playing: &Playing) {
        // a direct speaker stopped from outside is Stopped; station and speaker stay (K3)
        if self.stream.direct
            && self.stream.session.is_none()
            && matches!(self.playback, Playback::Idle)
        {
            if playing.state.is_idle() && self.station_state == SavedState::Playing {
                self.hold.unfed_reads += 1;
                if self.hold.unfed_reads >= 2 {
                    self.hold.unfed_reads = 0;
                    self.station_state = SavedState::Stopped;
                }
            } else {
                self.hold.unfed_reads = 0;
            }
            return;
        }
        if self.stream.session.is_none()
            || self.hold.pause.is_some()
            || !matches!(self.playback, Playback::Idle)
            || !(self.is_playing() || self.hold.unfed_reads > 0)
        {
            self.hold.unfed_reads = 0;
            return;
        }
        let foreign = self.is_foreign(playing);
        let stopped = playing.state.is_idle() || playing.state == TransportState::Paused;
        if !foreign && !stopped {
            self.hold.unfed_reads = 0;
            return;
        }
        // a read made before the speaker settled is not enough: twice in a row
        self.hold.unfed_reads += 1;
        if self.hold.unfed_reads < 2 {
            return;
        }
        if let Some(session) = &self.stream.session {
            session.pause_feed();
        }
        self.enter_pause(if foreign {
            PauseReason::SomethingElse
        } else {
            PauseReason::StoppedOnSpeaker
        });
    }

    /// The paused state, shown when the speaker is read.
    pub(super) fn show_pause(&self, playing: &mut Playing) {
        playing.state = TransportState::Paused;
        if self.stream.session.is_none()
            && let Some(station) = self.stopped_station()
        {
            playing.title = Some(station.name.clone());
            playing.quality = Some(station.quality()).filter(|q| !q.is_empty());
            playing.container = station.container.clone();
            playing.station_url = Some(station.url);
        }
    }

    /// The speaker did not answer for `GONE` (K1).
    pub(super) fn on_read_failed(&mut self) {
        if !self.switches.fifo_pause || self.stream.session.is_none() && !self.stream.direct {
            return;
        }
        let since = *self
            .hold
            .read_failing_since
            .get_or_insert_with(Instant::now);
        if since.elapsed() < self.limits.gone {
            return;
        }
        self.hold.read_failing_since = None;
        let name = self
            .active_renderer()
            .map(|r| r.name.clone())
            .unwrap_or_default();
        self.mark_active_not_found();
        if let Some(session) = self.stream.session.take() {
            session.pause_feed();
            self.hold.kept = Some(session.buffer());
            self.enter_pause(PauseReason::Gone(name));
        } else {
            // a direct speaker has no buffer: Stopped
            self.stream.direct = false;
            self.station_state = crate::config::SavedState::Stopped;
            self.emit(Event::SpeakerGone { speaker: name });
        }
        self.active = None;
        self.playing = None;
        self.playback = Playback::Idle;
    }

    /// Time moves on: nothing fed for `HOLD` closes the station and drops the buffer.
    pub(super) fn tick_hold(&mut self) {
        let Some(since) = self.hold.since else { return };
        if since.elapsed() < self.limits.hold || !matches!(self.playback, Playback::Idle) {
            return;
        }
        self.clear_hold();
        self.stream.session = None;
        self.station_state = crate::config::SavedState::Stopped;
        if let Some(p) = self.playing.as_mut() {
            p.state = TransportState::Stopped;
        }
        if self.active.is_some() {
            self.deferred.push(Command::Stop);
        }
        self.emit(Event::HoldExpired);
    }
}

impl Player {
    /// A start failed. Without [`Player::with_failure_lines`] it is only said; with it, the line
    /// of what failed is emptied (R17).
    pub(super) fn on_start_failed(
        &mut self,
        station: String,
        fault: super::StartFault,
        error: String,
    ) -> Vec<Command> {
        if matches!(
            self.playback,
            Playback::Starting { .. } | Playback::Resuming
        ) {
            self.playback = Playback::Idle;
        }
        if !self.switches.failure_lines {
            self.emit(Event::Failed(super::Failure::Failed {
                action: super::Action::Play,
                error,
            }));
            return Vec::new();
        }
        let url = self
            .stations
            .iter()
            .find(|s| s.name == station)
            .map(|s| s.url.clone());
        match fault {
            super::StartFault::Station => {
                // the station is no longer current, and is marked down; to try again, press its
                // play button
                if let Some(url) = &url {
                    self.marks.down.insert(url.clone());
                }
                self.picked = None;
                self.last_started = None;
                self.station_state = crate::config::SavedState::Stopped;
                self.emit(Event::StationFailed { station, error });
            }
            super::StartFault::Speaker => {
                // the speaker is no longer active; the station stays current; it is marked
                // *Not found* and the search runs
                self.mark_active_not_found();
                let speaker = self
                    .active_renderer()
                    .map(|r| r.name.clone())
                    .unwrap_or_default();
                self.active = None;
                self.playing = None;
                self.picked = url;
                self.emit(Event::SpeakerFailed { speaker, error });
            }
            super::StartFault::Stream => {
                self.picked = url;
                let speaker = self
                    .active_renderer()
                    .map(|r| r.name.clone())
                    .unwrap_or_default();
                self.emit(Event::StreamRefused {
                    speaker,
                    station,
                    error,
                });
            }
        }
        Vec::new()
    }
}

impl Player {
    /// A station that sends no audio for `RECONNECT` is a station failure (P8, E1): the station
    /// is no longer current, the buffer is dropped and the state is Stopped.
    pub(super) fn tick_station_silent(&mut self) {
        // a station that stops sending while paused is waited for until `HOLD` (P2a)
        if !matches!(self.playback, Playback::Idle) || self.hold.pause.is_some() {
            return;
        }
        // the buffer plays on until it is used up; then the wait for the station counts (P8)
        let silent = self.stream.session.as_ref().is_some_and(|session| {
            let status = session.status();
            status.buffered.is_zero()
                && status
                    .silent_for
                    .is_some_and(|silent| silent >= self.limits.reconnect)
        });
        if !silent {
            return;
        }
        let name = self
            .last_started
            .as_deref()
            .and_then(|url| crate::playlist::find_by_url(&self.stations, url))
            .map(|s| s.name.clone())
            .unwrap_or_default();
        if let Some(url) = self.last_started.clone() {
            self.marks.down.insert(url);
        }
        self.clear_hold();
        self.stream.session = None;
        self.stream.buffer = None;
        self.picked = None;
        self.last_started = None;
        self.station_state = crate::config::SavedState::Stopped;
        if let Some(p) = self.playing.as_mut() {
            p.state = TransportState::Stopped;
        }
        if self.active.is_some() {
            self.deferred.push(Command::Stop);
        }
        self.emit(Event::StationFailed {
            station: name,
            error: "the station stopped sending".to_string(),
        });
    }
}

impl Player {
    /// The speaker that was just loaded did not answer (B8): a speaker failure. It is marked
    /// *Not found*, the search runs, and the speaker that was active before stays active.
    pub(super) fn on_load_failed(&mut self, error: String) -> Vec<Command> {
        let before = self.pending_load.take().flatten();
        let speaker = self
            .active_renderer()
            .map(|r| r.name.clone())
            .unwrap_or_default();
        self.mark_active_not_found();
        self.active = before.and_then(|uuid| self.renderers.iter().position(|r| r.uuid == uuid));
        self.playing = None;
        self.emit(Event::SpeakerFailed { speaker, error });
        if self.active.is_some() {
            vec![Command::Refresh]
        } else {
            Vec::new()
        }
    }
}
