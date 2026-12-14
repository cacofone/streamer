use super::*;

impl Player {
    /// The station list changed, because the playlist file was edited (A8): returns the addresses
    /// of the stations that are gone for good. A station that is gone stays current while it
    /// plays or is paused; once it is stopped it is cleared (see `tick`).
    pub fn replace_stations(&mut self, stations: Vec<Station>) -> Vec<String> {
        let removed: Vec<String> = self
            .stations
            .iter()
            .filter(|old| !stations.iter().any(|s| s.url == old.url))
            .map(|old| old.url.clone())
            .collect();
        let names: Vec<String> = self
            .stations
            .iter()
            .filter(|old| removed.contains(&old.url))
            .map(|old| old.name.clone())
            .collect();
        self.stations = stations;
        self.marks.down.retain(|url| !removed.contains(url));
        if !names.is_empty() {
            self.emit(Event::StationsRemoved { names });
        }
        removed
    }

    /// A station that is gone from the list and not playing or paused is no longer current (A8).
    pub(super) fn tick_gone_station(&mut self) {
        if self.is_playing()
            || self.hold.pause.is_some()
            || !matches!(self.playback, Playback::Idle)
        {
            return;
        }
        let gone = |url: &str| !self.stations.iter().any(|s| s.url == url);
        if self.picked.as_deref().is_some_and(gone) {
            self.picked = None;
        }
        if self.last_started.as_deref().is_some_and(gone) {
            self.last_started = None;
        }
    }

    /// The addresses of the stations that are marked *down*, in a stable order.
    pub fn down_urls(&self) -> Vec<String> {
        let mut urls: Vec<String> = self.marks.down.iter().cloned().collect();
        urls.sort();
        urls
    }

    /// Whether the speaker is marked *Not found*: it did not answer for `GONE`, or failed, and
    /// has not been found since (K1, K7, B10).
    pub fn is_not_found(&self, uuid: &str) -> bool {
        self.marks.not_found.contains(uuid)
    }

    /// Marks the speaker that is active *Not found*, and has the search run again (E3, K1).
    pub(super) fn mark_active_not_found(&mut self) {
        if let Some(uuid) = self.active_renderer().map(|r| r.uuid.clone()) {
            self.marks.lost.insert(uuid.clone());
            self.marks.not_found.insert(uuid);
            self.deferred.push(Command::Scan);
        }
    }

    /// Checks the streams of the stations with these indices in [`Player::stations`], and
    /// records what is found in the playlist.
    pub fn check(&mut self, indices: &[usize]) -> Vec<Command> {
        if self.checking.is_some() {
            self.emit(Event::CheckRunning);
            return Vec::new();
        }
        let stations: Vec<(usize, Station)> = indices
            .iter()
            .filter_map(|&i| self.stations.get(i).map(|s| (i + 1, s.clone())))
            .collect();
        if stations.is_empty() {
            return Vec::new();
        }
        self.checking = Some((0, stations.len()));
        vec![Command::Check(stations)]
    }

    /// Checks the streams of every station.
    pub fn check_all(&mut self) -> Vec<Command> {
        let all: Vec<usize> = (0..self.stations.len()).collect();
        self.check(&all)
    }

    /// Picks the station with this index: it is shown in the player, and play starts it. A pick
    /// is held until a station starts.
    pub fn pick_index(&mut self, index: usize) {
        if let Some(station) = self.stations.get(index) {
            self.picked = Some(station.url.clone());
        }
    }

    /// The address of the station that is picked, for the list to mark it.
    pub fn picked_url(&self) -> Option<&str> {
        self.picked.as_deref()
    }

    /// The picked station, when the player shows no station of the renderer in its place: nothing
    /// is loading, and the renderer is stopped or not read yet.
    pub fn picked_station(&self) -> Option<&Station> {
        if self.starting_name().is_some()
            || self.playing.as_ref().is_some_and(|p| !p.state.is_idle())
        {
            return None;
        }
        let url = self.picked.as_deref()?;
        self.stations.iter().find(|s| s.url == url)
    }
}
