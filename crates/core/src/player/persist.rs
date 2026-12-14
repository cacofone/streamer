use super::*;

impl Player {
    /// Tells the player about the renderer that was used last (from the configuration file).
    /// Unless a renderer was asked for by name, it is looked for at its saved address first,
    /// which takes a moment where a search takes seconds.
    pub fn with_saved_renderer(mut self, saved: Option<SavedRenderer>) -> Player {
        if self.saved.device_hint.is_none()
            && let Some(saved) = &saved
        {
            self.search = Search::Connecting(saved.name.clone());
        }
        self.saved.renderer = saved;
        self
    }

    /// Tells the player about the station that was started last (from the configuration file).
    /// With `start` it is started again, once the renderer's state is first known and shows that
    /// it is not playing something else.
    pub fn with_saved_station(mut self, saved: Option<SavedStation>, start: bool) -> Player {
        if start {
            self.saved.autostart = saved.as_ref().map(|s| (s.url.clone(), s.state));
        } else if let Some(saved) = &saved {
            // nothing is started, but the station is shown as the current one, stopped: Play
            // starts it (S2a); a station that is no longer in the playlist is not shown (S2b)
            self.picked = Some(saved.url.clone());
        }
        self.saved.station = saved;
        self
    }

    /// What to do first: find the saved renderer, or else search.
    pub fn first_command(&self) -> Command {
        match (&self.search, &self.saved.renderer) {
            (Search::Connecting(_), Some(saved)) => Command::Connect(saved.clone()),
            _ => Command::Scan,
        }
    }

    /// Writes the renderer and the station in use into the configuration file, when they are not
    /// what it says already, so that the next start finds them without a search. A failure is
    /// told as an [`Event::SaveFailed`].
    pub fn save_config(&mut self) {
        let Some(path) = self.saved.config_path.clone() else {
            return;
        };
        for (uuid, format, settings) in self.format_caps.take_changed() {
            let saved = crate::config::SavedFormat::of(format, settings);
            if let Err(error) = crate::config::save_format(&path, &uuid, &saved) {
                tracing::debug!(%error, "the configuration could not be written");
                self.emit(Event::SaveFailed {
                    what: SaveTarget::Renderer,
                    error: error.to_string(),
                });
            }
        }
        if let Some(saved) = self.renderer_to_save()
            && let Err(error) = crate::config::save_renderer(&path, &saved)
        {
            tracing::debug!(%error, "the configuration could not be written");
            self.emit(Event::SaveFailed {
                what: SaveTarget::Renderer,
                error: error.to_string(),
            });
        }
        if let Some(saved) = self.station_to_save()
            && let Err(error) = crate::config::save_station(&path, &saved)
        {
            tracing::debug!(%error, "the configuration could not be written");
            self.emit(Event::SaveFailed {
                what: SaveTarget::Station,
                error: error.to_string(),
            });
        }
    }

    /// The station to write into the configuration file: the one that was started last, and what
    /// it is doing, when the file does not say so. Asking again gives `None` until another
    /// station is started.
    pub fn station_to_save(&mut self) -> Option<SavedStation> {
        let url = self.last_started.as_ref()?;
        let name = self
            .stations
            .iter()
            .find(|s| &s.url == url)
            .map_or_else(|| url.clone(), |s| s.name.clone());
        let saved = SavedStation {
            name,
            url: url.clone(),
            state: self.station_state,
        };
        if self.saved.station.as_ref() == Some(&saved) {
            return None;
        }
        self.saved.station = Some(saved.clone());
        Some(saved)
    }

    /// The renderer to write into the configuration file, when the one in use is not what the
    /// file says. Asking again gives `None` until the renderer changes.
    pub fn renderer_to_save(&mut self) -> Option<SavedRenderer> {
        let active = self.active_renderer()?;
        let now = SavedRenderer {
            name: active.name.clone(),
            uuid: active.uuid.clone(),
            location: active.location.clone(),
        };
        if self.saved.renderer.as_ref() == Some(&now) {
            return None;
        }
        self.saved.renderer = Some(now.clone());
        Some(now)
    }
}
