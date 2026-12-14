use super::*;

impl Player {
    // ---- what the user does ----

    /// Starts this station, unless it is on already; while it loads behind the one that plays, a
    /// second ask goes over to it without waiting for its buffer to fill.
    pub fn play(&mut self, station: &Station) -> Vec<Command> {
        let station = station.clone();
        self.with_renderer(|player| player.play_now(station))
    }

    /// Starts the station with this index in [`Player::stations`].
    pub fn play_index(&mut self, index: usize) -> Vec<Command> {
        match self.stations.get(index).cloned() {
            Some(station) => self.play(&station),
            None => Vec::new(),
        }
    }

    pub(super) fn play_now(&mut self, station: Station) -> Vec<Command> {
        // the station that is already playing (or starting, or being resumed) is not started
        // again: the user is told, and nothing happens
        if let Some(state) = self.already(&station) {
            // without one change at a time, the station that loads behind the one that plays: a
            // second ask does not wait for its buffer to fill
            if !self.switches.one_change_at_a_time
                && state == Already::Starting
                && let Playback::Switching(Switch {
                    incoming,
                    handover: None,
                    ..
                }) = &self.playback
                && let Some(live) = &incoming.live
            {
                live.release();
                self.emit(Event::GoingOverNow {
                    station: station.name,
                });
                return Vec::new();
            }
            self.emit(Event::Already {
                station: station.name,
                state,
            });
            return Vec::new();
        }
        if self.switches.one_change_at_a_time {
            // one change at a time: while a station starts or a switch is under way, no other
            // station is started
            if self.say_change_underway() {
                return Vec::new();
            }
        } else if self.plays_in().is_some() {
            // the stream has gone over already: the old station is only played out
            self.emit(Event::HandoverUnderway);
            return Vec::new();
        }
        vec![self.start(station)]
    }

    /// The name of the station that is starting or switched to, while that is under way.
    pub(super) fn change_underway(&self) -> Option<String> {
        match &self.playback {
            Playback::Starting { name, .. } => Some(name.clone()),
            Playback::Switching(switch) => Some(switch.incoming.name.clone()),
            _ => None,
        }
    }

    /// Tells that a change is under way, when it is: returns whether it was.
    pub(super) fn say_change_underway(&mut self) -> bool {
        let Some(station) = self.change_underway() else {
            return false;
        };
        self.emit(Event::ChangeUnderway { station });
        true
    }

    /// Pauses what plays and resumes what is paused. A station that was left paused when the
    /// program was left last is started, from live.
    pub fn pause_or_resume(&mut self) -> Vec<Command> {
        if self.switches.fifo_pause {
            if self.hold.pause.is_some() {
                return self.with_renderer(|player| player.resume_paused());
            }
            if let Some(commands) = self.pause_feeding() {
                return commands;
            }
        }
        // no station is shown, but one is picked: play starts it
        if let Some(station) = self.picked_station().cloned() {
            return self.with_renderer(|player| vec![player.start(station)]);
        }
        if let Playback::Held(url) = &self.playback
            && let Some(station) = self.stations.iter().find(|s| s.url == *url).cloned()
        {
            return self.with_renderer(|player| vec![player.start(station)]);
        }
        // After a stop nothing is loaded that could be resumed: the stream that was playing is
        // gone, and the renderer still holds its address. The station is started again, from live.
        if self.station_state == SavedState::Stopped
            && !self.is_playing()
            && !matches!(self.playback, Playback::Starting { .. })
            && let Some(station) = self.stopped_station()
        {
            return self.with_renderer(|player| vec![player.start(station)]);
        }
        match self.playback {
            // nothing to pause or resume yet
            Playback::Starting { .. } => return Vec::new(),
            // not while a switch is under way (R14)
            Playback::Switching(_) if self.switches.one_change_at_a_time => return Vec::new(),
            Playback::Resuming => {
                // a second resume would start the stream again while it is starting again
                self.emit(Event::AlreadyResuming);
                return Vec::new();
            }
            _ => {}
        }
        let command = match self.pause_action() {
            PauseAction::Pause => Command::Pause,
            PauseAction::Resume => Command::Resume,
        };
        self.with_renderer(|player| {
            if command == Command::Resume && !matches!(player.playback, Playback::Switching(_)) {
                player.playback = Playback::Resuming;
            }
            vec![command]
        })
    }

    /// The station that was stopped, if it is still in the playlist: the one started last, or else
    /// the one that the configuration file holds.
    pub(super) fn stopped_station(&self) -> Option<Station> {
        let url = self
            .last_started
            .as_deref()
            .or_else(|| self.saved.station.as_ref().map(|s| s.url.as_str()))?;
        self.stations.iter().find(|s| s.url == url).cloned()
    }

    /// What [`Player::pause_or_resume`] does now.
    pub fn pause_action(&self) -> PauseAction {
        if self.is_playing() {
            PauseAction::Pause
        } else {
            PauseAction::Resume
        }
    }

    /// Stops.
    pub fn stop(&mut self) -> Vec<Command> {
        self.with_renderer(|player| {
            if player.switches.fifo_pause {
                // Stop closes the station and drops the buffer; a move that is under way is over
                if player.stream.moving && matches!(player.playback, Playback::Starting { .. }) {
                    player.playback = Playback::Idle;
                }
                player.clear_hold();
            }
            vec![Command::Stop]
        })
    }

    /// Turns the volume up by one step.
    pub fn volume_up(&mut self) -> Vec<Command> {
        self.change_volume(VOLUME_STEP)
    }

    /// Turns the volume down by one step.
    pub fn volume_down(&mut self) -> Vec<Command> {
        self.change_volume(-VOLUME_STEP)
    }

    /// A change of the volume: it un-mutes first (V3), with `with_failure_lines`.
    pub(super) fn change_volume(&mut self, step: i16) -> Vec<Command> {
        let unmute = self.switches.failure_lines && self.is_muted();
        self.with_renderer(|_| {
            let mut commands = Vec::new();
            if unmute {
                commands.push(Command::Mute(false));
            }
            commands.push(Command::Volume(step));
            commands
        })
    }

    /// Mutes the renderer, or unmutes it when it is muted.
    pub fn toggle_mute(&mut self) -> Vec<Command> {
        let muted = self.is_muted();
        self.with_renderer(|_| vec![Command::Mute(!muted)])
    }

    /// Gives up the station that loads behind the one that plays, which goes on. Nothing happens
    /// when no station loads behind it.
    pub fn cancel_switch(&mut self) -> Vec<Command> {
        if !self.is_tuning() {
            return Vec::new();
        }
        self.playback = Playback::Idle;
        self.emit(Event::SwitchCancelled);
        vec![Command::CancelSwitch]
    }
}
