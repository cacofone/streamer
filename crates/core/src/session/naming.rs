use super::*;

/// What the renderer shows as the title of the stream when it is not told the station.
pub(super) const STREAM_TITLE: &str = "Cacofone";

/// The station the renderer is told about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Named {
    pub(super) name: String,
    pub(super) logo: Option<String>,
    /// What the audio is: shown by renderers that show the format.
    pub(super) audio: Option<AudioInfo>,
    /// The MIME type the stream is announced as.
    pub(super) mime: &'static str,
}

impl Named {
    pub(super) fn of(
        station: &Station,
        handoff: HandoffMode,
        format: OutputFormat,
        mime: &'static str,
    ) -> Named {
        let generic = Named::generic(format, mime);
        if handoff == HandoffMode::Off {
            return generic;
        }
        Named {
            name: station.name.clone(),
            logo: station.logo.clone(),
            ..generic
        }
    }

    pub(super) fn generic(format: OutputFormat, mime: &'static str) -> Named {
        Named {
            name: STREAM_TITLE.to_string(),
            logo: None,
            audio: Some(AudioInfo {
                sample_rate: format.rate,
                bits: format.bits,
                channels: crate::stream::pcm::CHANNELS,
            }),
            mime,
        }
    }

    pub(super) fn meta<'a>(&'a self, track: Option<&'a TrackInfo>) -> StreamMeta<'a> {
        StreamMeta {
            station: &self.name,
            logo: self.logo.as_deref(),
            mime: Some(self.mime),
            track,
            audio: self.audio,
        }
    }
}

/// What the session and the tasks that belong to it share.
pub(super) struct Told {
    /// The station the renderer was told about last.
    pub(super) named: Mutex<Named>,
    /// The song it was told about last.
    pub(super) song: Mutex<Option<TrackInfo>>,
    /// Whether the renderer takes a next address. It is given up for good when it does not.
    pub(super) handoffs: AtomicBool,
    /// Where on the stream's clock the renderer was last started afresh: it played nothing of
    /// what came before, whatever lag it had.
    pub(super) started_at: Mutex<Duration>,
}
