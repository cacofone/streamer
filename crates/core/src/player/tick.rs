use super::*;

impl Player {
    /// The computer was asleep (E7). A station that went through this program is stopped, with the
    /// speaker and the station kept: Play is a fresh start. A direct speaker plays on by itself
    /// and shows what it reports.
    pub fn woke_up(&mut self) -> Vec<Command> {
        if !self.switches.failure_lines || self.stream.session.is_none() {
            return Vec::new();
        }
        self.clear_hold();
        self.stream.session = None;
        self.station_state = SavedState::Stopped;
        if let Some(p) = self.playing.as_mut() {
            p.state = crate::upnp::TransportState::Stopped;
        }
        self.emit(Event::Slept);
        vec![Command::Stop]
    }

    /// Moves time on: a station whose hand-over time has come is shown as the one that plays.
    /// Call it often (ten times a second) while [`Player::plays_in`] is some.
    pub fn tick(&mut self) {
        if self.switches.fifo_pause {
            self.tick_hold();
        }
        if self.switches.failure_lines {
            self.tick_station_silent();
            self.tick_gone_station();
        }
        if self.plays_in().is_some_and(|left| left.is_zero()) {
            self.flush_handover("timer");
        }
    }

    /// Reads the state of the buffers and the song again, before they are shown: the buffer fills
    /// and drains all the time.
    pub fn sync_meters(&mut self) {
        let loading = match &self.playback {
            Playback::Starting { loading, .. } => loading.as_ref(),
            _ => None,
        };
        self.stream.buffer = self
            .stream
            .session
            .as_ref()
            .map(|session| session.status())
            .or_else(|| loading.map(|live| live.status()));
        if let Playback::Switching(switch) = &mut self.playback {
            let incoming = &mut switch.incoming;
            incoming.buffer = incoming.live.as_ref().map(|live| live.status());
        }
        // While a station loads behind the one that plays, and until it is heard, the song of the
        // old one stays. The song is read from the relay's timeline, which runs ahead of the
        // clock when the renderer takes a new connection's first seconds at once, so it would
        // clear the song before the station changes.
        if !matches!(self.playback, Playback::Switching(_)) {
            self.stream.track = self
                .stream
                .session
                .as_ref()
                .and_then(|session| session.track());
        }
    }
}
