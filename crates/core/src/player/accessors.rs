use super::*;

impl Player {
    /// Whether the active speaker does not allow volume changes now: it refused one while it was
    /// stopped, and has not played since (V2).
    pub fn volume_locked(&self) -> bool {
        self.active_renderer()
            .is_some_and(|r| self.marks.volume_locked.contains(&r.uuid) && !self.is_playing())
    }

    // ---- what the front end shows ----

    /// The stations of the playlist, with what checks have found.
    pub fn stations(&self) -> &[Station] {
        &self.stations
    }

    /// The renderers that were found.
    pub fn renderers(&self) -> &[Renderer] {
        &self.renderers
    }

    /// The index in [`Player::renderers`] of the renderer being controlled.
    pub fn active(&self) -> Option<usize> {
        self.active
    }

    /// The renderer being controlled.
    pub fn active_renderer(&self) -> Option<&Renderer> {
        self.active.and_then(|i| self.renderers.get(i))
    }

    /// Where the player is in finding renderers.
    pub fn search(&self) -> &Search {
        &self.search
    }

    /// Whether a search for renderers is running now.
    pub fn is_searching(&self) -> bool {
        self.search != Search::Idle
    }

    /// What is being started on the renderer.
    pub fn playback(&self) -> &Playback {
        &self.playback
    }

    /// What the renderer is doing, as it was read last (with the station that this program put
    /// in its stream).
    pub fn playing(&self) -> Option<&Playing> {
        self.playing.as_ref()
    }

    /// How full the buffer of the station is, as of the last [`Player::sync_meters`].
    pub fn buffer(&self) -> Option<&LiveStatus> {
        self.stream.buffer.as_ref()
    }

    /// The song from the stream of this program, as of the last [`Player::sync_meters`]. See
    /// [`Player::current_track`] for the song to show.
    pub fn track(&self) -> Option<&TrackInfo> {
        self.stream.track.as_ref()
    }

    /// The stream the renderer is played to, while one plays.
    pub fn session(&self) -> Option<&Arc<PcmSession>> {
        self.stream.session.as_ref()
    }

    /// A check of streams that is running: how many are done, of how many.
    pub fn checking(&self) -> Option<(usize, usize)> {
        self.checking
    }

    /// The address of the station that was started last from here.
    pub fn last_started(&self) -> Option<&str> {
        self.last_started.as_deref()
    }

    /// Whether the renderer is muted, as it was read last.
    pub fn is_muted(&self) -> bool {
        self.playing.as_ref().and_then(|p| p.muted).unwrap_or(false)
    }

    /// What happened since the last call, oldest first, for the front end to show.
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    pub(crate) fn emit(&mut self, event: Event) {
        self.events.push(event);
    }

    /// Tells the front end, and asks for nothing more.
    pub(super) fn say(&mut self, event: Event) -> Vec<Command> {
        self.emit(event);
        Vec::new()
    }
}
