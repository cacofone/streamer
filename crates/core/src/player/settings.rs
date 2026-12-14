use super::*;

impl Player {
    /// Tells what the configuration file says each renderer plays at most, so that it is sent
    /// no more than that from the first station on.
    pub fn with_known_formats(
        self,
        formats: std::collections::BTreeMap<String, crate::config::SavedFormat>,
    ) -> Player {
        self.format_caps
            .seed(formats.iter().map(|(uuid, f)| crate::formats::Entry {
                uuid,
                cap: f.cap(),
                settings: f.settings(),
            }));
        self
    }

    /// What the renderers are found to take. A copy of the handle shares the same memory: the
    /// commands that start streams are given one, so that what they learn is kept here.
    pub fn format_caps(&self) -> FormatCaps {
        self.format_caps.clone()
    }

    /// The limit that was found for the renderer with this index (see [`FormatCaps::limit`]).
    pub fn format_limit(&self, index: usize) -> Option<crate::stream::pcm::OutputFormat> {
        self.renderers
            .get(index)
            .and_then(|r| self.format_caps.limit(&r.uuid))
    }

    /// What was chosen for the renderer with this index: how it is played to, and the quality.
    pub fn speaker_settings(&self, index: usize) -> crate::formats::SpeakerSettings {
        self.renderers
            .get(index)
            .map(|r| self.format_caps.settings(&r.uuid))
            .unwrap_or_default()
    }

    /// Chooses how the renderer with this index is played to, from the next station that is
    /// started on. The file is told when the player saves.
    pub fn set_playback(&mut self, index: usize, playback: crate::formats::Playback) {
        if let Some(renderer) = self.renderers.get(index) {
            let uuid = renderer.uuid.clone();
            let before = self.format_caps.settings(&uuid);
            self.format_caps.set_playback(&uuid, playback);
            self.say_applies_at_next_play(index, &uuid, before);
        }
    }

    /// A setting of the active speaker that changed while it plays or is paused takes effect at
    /// the next play, not now (G1): the user is told, and what plays is not interrupted.
    pub(super) fn say_applies_at_next_play(
        &mut self,
        index: usize,
        uuid: &str,
        before: crate::formats::SpeakerSettings,
    ) {
        if self.switches.failure_lines
            && self.active == Some(index)
            && (self.is_playing() || self.hold.pause.is_some())
            && self.format_caps.settings(uuid) != before
        {
            self.emit(Event::AppliesAtNextPlay);
        }
    }

    /// Chooses the quality that is sent to the renderer with this index, from the next station
    /// that is started on. The file is told when the player saves.
    pub fn set_quality(&mut self, index: usize, quality: crate::formats::Quality) {
        if let Some(renderer) = self.renderers.get(index) {
            let uuid = renderer.uuid.clone();
            let before = self.format_caps.settings(&uuid);
            self.format_caps.set_quality(&uuid, quality);
            self.say_applies_at_next_play(index, &uuid, before);
        }
    }

    /// Forgets the format that was found for the renderer with this index: the best format is
    /// tried again, and the limit found out again.
    pub fn forget_format_limit(&mut self, index: usize) {
        if let Some(renderer) = self.renderers.get(index) {
            self.format_caps.forget_limit(&renderer.uuid);
        }
    }
}
