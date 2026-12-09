//! The transport state of a renderer (`CurrentTransportState` of `AVTransport`), as a type.

use std::fmt;

use serde::{Serialize, Serializer};

/// What a renderer's transport is doing, as it reports it.
///
/// Front ends match on this instead of on the UPnP strings. A value the standard does not name
/// is kept as it was sent, in [`TransportState::Other`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TransportState {
    /// `PLAYING`.
    Playing,
    /// `PAUSED_PLAYBACK`.
    Paused,
    /// `PAUSED_RECORDING`.
    PausedRecording,
    /// `STOPPED`.
    Stopped,
    /// `TRANSITIONING`: loading or buffering.
    Transitioning,
    /// `NO_MEDIA_PRESENT`.
    NoMediaPresent,
    /// Any other value, as sent; `UNKNOWN` when the renderer sent none.
    Other(String),
    /// No state has been read.
    #[default]
    Unknown,
}

impl TransportState {
    /// Reads the value of `CurrentTransportState`. An empty value is [`TransportState::Unknown`].
    pub fn parse(text: &str) -> TransportState {
        match text.trim() {
            "PLAYING" => TransportState::Playing,
            "PAUSED_PLAYBACK" => TransportState::Paused,
            "PAUSED_RECORDING" => TransportState::PausedRecording,
            "STOPPED" => TransportState::Stopped,
            "TRANSITIONING" => TransportState::Transitioning,
            "NO_MEDIA_PRESENT" => TransportState::NoMediaPresent,
            "" | "UNKNOWN" => TransportState::Unknown,
            other => TransportState::Other(other.to_string()),
        }
    }

    /// The UPnP name of the state, such as `PAUSED_PLAYBACK`.
    pub fn as_str(&self) -> &str {
        match self {
            TransportState::Playing => "PLAYING",
            TransportState::Paused => "PAUSED_PLAYBACK",
            TransportState::PausedRecording => "PAUSED_RECORDING",
            TransportState::Stopped => "STOPPED",
            TransportState::Transitioning => "TRANSITIONING",
            TransportState::NoMediaPresent => "NO_MEDIA_PRESENT",
            TransportState::Other(text) => text,
            TransportState::Unknown => "UNKNOWN",
        }
    }

    /// Whether the renderer is playing.
    pub fn is_playing(&self) -> bool {
        *self == TransportState::Playing
    }

    /// Whether the renderer is paused (playback or recording).
    #[cfg(test)]
    pub(crate) fn is_paused(&self) -> bool {
        matches!(
            self,
            TransportState::Paused | TransportState::PausedRecording
        )
    }

    /// Whether the renderer is loading or buffering.
    pub fn is_transitioning(&self) -> bool {
        *self == TransportState::Transitioning
    }

    /// Whether nothing plays and nothing is about to: stopped, or nothing loaded.
    pub fn is_idle(&self) -> bool {
        matches!(
            self,
            TransportState::Stopped | TransportState::NoMediaPresent
        )
    }

    /// Whether the renderer is busy with something: playing it, or loading it.
    pub(crate) fn is_busy(&self) -> bool {
        self.is_playing() || self.is_transitioning()
    }
}

impl fmt::Display for TransportState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<&str> for TransportState {
    fn from(text: &str) -> TransportState {
        TransportState::parse(text)
    }
}

/// Serialized as its UPnP name, so that JSON output keeps the strings it always had.
impl Serialize for TransportState {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_named_state_reads_back_as_itself() {
        for text in [
            "PLAYING",
            "PAUSED_PLAYBACK",
            "PAUSED_RECORDING",
            "STOPPED",
            "TRANSITIONING",
            "NO_MEDIA_PRESENT",
            "UNKNOWN",
            "CUSTOM_STATE",
        ] {
            assert_eq!(TransportState::parse(text).as_str(), text);
        }
    }

    #[test]
    fn an_empty_state_is_unknown() {
        assert_eq!(TransportState::parse(""), TransportState::Unknown);
        assert_eq!(TransportState::parse("  "), TransportState::Unknown);
    }

    #[test]
    fn the_groups_of_states() {
        assert!(TransportState::Playing.is_busy());
        assert!(TransportState::Transitioning.is_busy());
        assert!(!TransportState::Paused.is_busy());
        assert!(TransportState::Stopped.is_idle());
        assert!(TransportState::NoMediaPresent.is_idle());
        assert!(!TransportState::Paused.is_idle());
        assert!(TransportState::PausedRecording.is_paused());
    }

    #[test]
    fn it_is_serialized_as_its_upnp_name() {
        let json = serde_json::to_string(&TransportState::Paused).unwrap();
        assert_eq!(json, "\"PAUSED_PLAYBACK\"");
    }
}
