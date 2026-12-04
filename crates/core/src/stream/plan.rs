//! Deciding how a stream gets to a renderer: as it is, or converted.

use super::probe::Container;
use super::relay::Conversion;

/// How to play a stream on a renderer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// Give the renderer the stream's own URL.
    Direct,
    /// Serve the stream, converted, from this program, and give the renderer that address.
    Relay {
        /// What to do to the data.
        conversion: Conversion,
        /// The MIME type of the converted stream.
        mime: &'static str,
    },
    /// The renderer cannot play this and nothing can be done: the text says why.
    Unsupported(String),
}

fn lists(sink: &[String], mime: &str) -> bool {
    sink.iter().any(|m| m == mime || m == "*" || m == "audio/*")
}

/// Whether the renderer's list of supported types (lowercase MIME types, without parameters)
/// has one for this container.
pub fn supports(sink: &[String], container: Container) -> bool {
    if container == Container::Wav && sink.iter().any(|m| m.starts_with("audio/l16")) {
        return true;
    }
    container.mime_types().iter().any(|mime| lists(sink, mime))
}

/// Chooses how to play a stream of this container on a renderer whose list of supported types
/// is `sink`. An empty list (the renderer would not say) and a container that is not
/// recognized both mean: try it as it is.
pub fn decide(container: Container, sink: &[String]) -> Plan {
    if sink.is_empty() || container == Container::Unknown || supports(sink, container) {
        return Plan::Direct;
    }
    if container == Container::OggFlac && supports(sink, Container::PlainFlac) {
        return Plan::Relay {
            conversion: Conversion::OggFlacToFlac,
            mime: "audio/flac",
        };
    }
    Plan::Unsupported(format!(
        "the renderer cannot play {} streams, and they cannot be converted to anything it plays",
        container.label()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sink(types: &[&str]) -> Vec<String> {
        types.iter().map(|t| t.to_string()).collect()
    }

    #[test]
    fn a_supported_container_goes_direct() {
        assert_eq!(
            decide(Container::OggFlac, &sink(&["audio/ogg", "audio/flac"])),
            Plan::Direct
        );
        assert_eq!(
            decide(Container::PlainFlac, &sink(&["audio/flac"])),
            Plan::Direct
        );
        assert_eq!(decide(Container::Mp3, &sink(&["audio/mpeg"])), Plan::Direct);
        assert_eq!(
            decide(Container::Wav, &sink(&["audio/l16;rate=44100;channels=2"])),
            Plan::Direct
        );
        assert_eq!(decide(Container::OggFlac, &sink(&["*"])), Plan::Direct);
    }

    #[test]
    fn unknown_things_are_tried_as_they_are() {
        assert_eq!(decide(Container::OggFlac, &[]), Plan::Direct);
        assert_eq!(
            decide(Container::Unknown, &sink(&["audio/mpeg"])),
            Plan::Direct
        );
    }

    #[test]
    fn ogg_flac_is_converted_for_a_renderer_that_has_flac_only() {
        // what the Marantz lists
        let marantz = sink(&["audio/mpeg", "audio/wav", "audio/flac", "audio/aac"]);
        assert_eq!(
            decide(Container::OggFlac, &marantz),
            Plan::Relay {
                conversion: Conversion::OggFlacToFlac,
                mime: "audio/flac"
            }
        );
    }

    #[test]
    fn what_cannot_be_converted_is_unsupported() {
        let marantz = sink(&["audio/mpeg", "audio/flac"]);
        let Plan::Unsupported(why) = decide(Container::OggVorbis, &marantz) else {
            panic!("expected unsupported");
        };
        assert!(why.contains("Ogg Vorbis"));
        assert!(matches!(
            decide(Container::OggFlac, &sink(&["audio/mpeg"])),
            Plan::Unsupported(_)
        ));
    }
}
