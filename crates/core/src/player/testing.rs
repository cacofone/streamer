use super::*;

/// Ways into the state of a [`Player`] that only tests of front ends need, to show a state
/// without going through the network. Not for anything else.
#[cfg(any(test, feature = "testing"))]
#[allow(missing_docs)]
impl Player {
    pub fn playing_mut(&mut self) -> &mut Option<Playing> {
        &mut self.playing
    }
    pub fn track_mut(&mut self) -> &mut Option<TrackInfo> {
        &mut self.stream.track
    }
    pub fn buffer_mut(&mut self) -> &mut Option<LiveStatus> {
        &mut self.stream.buffer
    }
    pub fn session_mut(&mut self) -> &mut Option<Arc<PcmSession>> {
        &mut self.stream.session
    }
    pub fn search_mut(&mut self) -> &mut Search {
        &mut self.search
    }
    pub fn renderers_mut(&mut self) -> &mut Vec<Renderer> {
        &mut self.renderers
    }
    pub fn active_mut(&mut self) -> &mut Option<usize> {
        &mut self.active
    }
    pub fn checking_mut(&mut self) -> &mut Option<(usize, usize)> {
        &mut self.checking
    }
    pub fn stations_mut(&mut self) -> &mut Vec<Station> {
        &mut self.stations
    }
    pub fn playback_mut(&mut self) -> &mut Playback {
        &mut self.playback
    }
    pub fn last_started_mut(&mut self) -> &mut Option<String> {
        &mut self.last_started
    }
    pub fn autostart_mut(&mut self) -> &mut Option<(String, SavedState)> {
        &mut self.saved.autostart
    }
    pub fn refresh_wanted_mut(&mut self) -> &mut bool {
        &mut self.refresh.wanted
    }
    pub fn last_scan_mut(&mut self) -> &mut Instant {
        &mut self.refresh.last_scan
    }
    pub fn pause_reason_mut(&mut self) -> &mut Option<PauseReason> {
        &mut self.hold.pause
    }
    /// A station was just asked for.
    pub fn set_starting(&mut self, name: &str) {
        self.playback = Playback::Starting {
            name: name.to_string(),
            loading: None,
        };
    }
    /// A paused station is being resumed.
    pub fn set_resuming(&mut self) {
        self.playback = Playback::Resuming;
    }
    /// This station loads behind the one that plays.
    pub fn set_incoming(&mut self, incoming: Incoming) {
        self.playback = Playback::Switching(Switch {
            incoming,
            asked: Instant::now(),
            handover: None,
        });
    }
    /// The stream has gone over, and the new station is heard in `wait`.
    pub fn set_handover_in(&mut self, wait: Duration) {
        if let Playback::Switching(switch) = &mut self.playback {
            switch.handover = Some(Handover {
                at: Instant::now() + wait,
                station: String::new(),
                station_url: String::new(),
            });
        }
    }
    /// Nothing is being started.
    pub fn clear_playback(&mut self) {
        self.playback = Playback::Idle;
    }
}
