use super::*;

impl Player {
    /// Searches for renderers again, from scratch.
    pub fn search_again(&mut self) -> Vec<Command> {
        self.search = Search::Scanning;
        vec![Command::Scan]
    }

    /// The renderers are about to be chosen from: they are listed as they are known, and one more
    /// search runs meanwhile, which adds to the list. Says so when there are none to choose from.
    pub fn list_renderers(&mut self) -> Vec<Command> {
        if self.renderers.is_empty() {
            self.emit(if self.search == Search::Idle {
                Event::NoRenderers
            } else {
                Event::StillSearching
            });
            return Vec::new();
        }
        self.search_in_background(true)
    }

    /// Controls the renderer with this index in [`Player::renderers`] from now on.
    pub fn choose_renderer(&mut self, index: usize) -> Vec<Command> {
        if index >= self.renderers.len() {
            return Vec::new();
        }
        // the user loads a speaker: it may be found again without being lost (K2)
        if let Some(renderer) = self.renderers.get(index) {
            self.marks.lost.remove(&renderer.uuid);
        }
        if self.switches.one_change_at_a_time
            && self.active != Some(index)
            && self.say_change_underway()
        {
            return Vec::new();
        }
        if self.switches.fifo_pause
            && self.active != Some(index)
            && let Some(commands) = self.move_to_speaker(index)
        {
            return commands;
        }
        if self.active != Some(index) {
            if self.switches.failure_lines {
                self.pending_load = Some(self.active_renderer().map(|r| r.uuid.clone()));
            }
            self.active = Some(index);
            self.hold.read_failing_since = None;
            self.playing = None;
            self.stream.session = None;
            // what was being started belonged to the renderer that was left; a station left
            // paused is shown on the new one as well
            if !matches!(self.playback, Playback::Held(_)) {
                self.playback = Playback::Idle;
            }
        }
        vec![Command::Refresh]
    }

    /// Runs `commands` only when a renderer is chosen; otherwise says why nothing happens.
    pub(super) fn with_renderer(
        &mut self,
        commands: impl FnOnce(&mut Player) -> Vec<Command>,
    ) -> Vec<Command> {
        if self.active_renderer().is_none() {
            let event = match &self.search {
                Search::Idle => Event::NoRendererSelected,
                // the speaker that was used last is still being looked for
                Search::Connecting(name) => Event::StillLookingFor { name: name.clone() },
                _ => Event::StillSearching,
            };
            self.emit(event);
            return Vec::new();
        }
        commands(self)
    }

    // ---- what the loop does ----

    /// Decides which of the commands that are due are run: a station that went over by itself
    /// is read from the renderer at once, and a read that is under way is not asked for again.
    pub fn admit(&mut self, mut commands: Vec<Command>) -> Vec<Command> {
        commands.append(&mut self.deferred);
        if std::mem::take(&mut self.refresh.wanted) {
            commands.push(Command::Refresh);
        }
        commands.retain(|command| {
            if *command != Command::Refresh {
                return true;
            }
            !std::mem::replace(&mut self.refresh.in_flight, true)
        });
        commands
    }

    /// Whether the renderers are due to be looked for again in the background, and if so, marks
    /// the search as running. It adds to the list and takes nothing away, so renderers that were
    /// found stay known.
    pub fn background_scan_due(&mut self) -> bool {
        !self.search_in_background(false).is_empty()
    }

    /// A search in the background, unless one runs. `now` is for the user's ask; without it the
    /// search waits for its time.
    pub(super) fn search_in_background(&mut self, now: bool) -> Vec<Command> {
        let waiting = !now && self.refresh.last_scan.elapsed() < BACKGROUND_SCAN_EVERY;
        if self.active.is_none() || self.search != Search::Idle || waiting {
            return Vec::new();
        }
        self.search = Search::Merging;
        self.refresh.last_scan = Instant::now();
        vec![Command::Scan]
    }

    /// The renderer to use without asking: the one asked for by name, or the only one.
    pub(super) fn choose_without_asking(&self) -> Option<usize> {
        let index = if let Some(hint) = &self.saved.device_hint {
            self.renderers.iter().position(|r| r.matches(hint))
        } else if self.switches.failure_lines {
            // the server never decides for the user (R10): a lone speaker only appears in the list
            None
        } else {
            (self.renderers.len() == 1).then_some(0)
        };
        // a speaker that was active and went away is not made active again by itself (K2)
        index.filter(|&i| !self.marks.lost.contains(&self.renderers[i].uuid))
    }
}
