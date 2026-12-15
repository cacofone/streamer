use super::*;

/// How the renderer is told about a new station (see the module).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HandoffMode {
    /// The renderer is not told: it shows `Cacofone`.
    Off,
    /// The new station is started afresh on the renderer.
    FreshStart,
    /// The renderer is given the stream again as its next stream, for the station and for each
    /// song.
    #[default]
    Gapless,
}

/// How a session plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PcmOptions {
    /// The audio that is wanted from a station before it is played or switched to.
    pub prefill: Duration,
    /// How long a station may take to fill that, before it is given up.
    pub load_limit: Duration,
    /// The relay.
    pub relay: RelayOptions,
    /// How the renderer is told about a new station.
    pub handoff: HandoffMode,
}

impl PcmOptions {
    /// A buffer of a station in this fixed format, of the length that is asked for.
    pub(super) fn live_config(&self, format: OutputFormat) -> LiveConfig {
        self.sized(LiveConfig::new(format, self.prefill))
    }

    pub(super) fn sized(&self, config: LiveConfig) -> LiveConfig {
        match self.relay.buffer {
            Some(buffer) => LiveConfig {
                prefill: config.prefill.min(buffer),
                ..config.with_capacity(buffer)
            },
            None => config,
        }
    }
}

impl Default for PcmOptions {
    fn default() -> PcmOptions {
        PcmOptions {
            prefill: Duration::from_secs(2),
            load_limit: crate::limits::STATION_START,
            relay: RelayOptions::default(),
            handoff: HandoffMode::default(),
        }
    }
}
