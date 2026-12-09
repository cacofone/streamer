//! Reading what a renderer answers: the playback status, times, and the lists in its replies.

use std::time::Duration;

use roxmltree::Document;
use serde::Serialize;

use crate::upnp::state::TransportState;

/// `H:MM:SS` (a fraction of a second is dropped) as a length of time.
pub(crate) fn parse_clock(text: &str) -> Option<Duration> {
    let mut seconds = 0u64;
    for part in text.trim().split(':') {
        let whole = part.split('.').next()?;
        seconds = seconds.checked_mul(60)?.checked_add(whole.parse().ok()?)?;
    }
    Some(Duration::from_secs(seconds))
}

/// The MIME types in a `Sink` value: `http-get:*:audio/flac:*,http-get:*:audio/mpeg:*`.
pub(crate) fn parse_sink(sink: &str) -> Vec<String> {
    let mut types: Vec<String> = Vec::new();
    for entry in sink.split(',').take(500) {
        let mut parts = entry.trim().split(':');
        let (_protocol, _network, mime) = (parts.next(), parts.next(), parts.next());
        let Some(mime) = mime else { continue };
        let mime = mime
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if !mime.is_empty() && !types.contains(&mime) {
            types.push(mime);
        }
    }
    types
}

/// `H:MM:SS`, the time format of `Seek`.
pub fn format_time(seconds: u32) -> String {
    format!(
        "{}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// What a renderer reports about its playback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlaybackStatus {
    /// What the transport is doing. Serialized as the UPnP name (`PLAYING`, ...), or as the
    /// other value the device sends (cleaned and shortened), or `UNKNOWN`.
    pub state: TransportState,
    /// The URL being played, if the device reports one.
    pub uri: Option<String>,
    /// The title from the device's metadata, if any.
    pub title: Option<String>,
    /// The artist from the device's metadata, if any.
    pub artist: Option<String>,
    /// The album from the device's metadata, if any.
    pub album: Option<String>,
    /// How far into the track, as `H:MM:SS`, if the device reports it.
    pub position: Option<String>,
    /// The length of the track, as `H:MM:SS`; `None` for a live stream or when unknown.
    pub duration: Option<String>,
}

/// Reads the answers of `GetTransportInfo` and `GetPositionInfo`.
pub(crate) fn parse_status(transport_info: &[u8], position_info: &[u8]) -> PlaybackStatus {
    let state = field(transport_info, "CurrentTransportState").unwrap_or_default();
    let uri = field(position_info, "TrackURI").filter(|u| u != "NOT_IMPLEMENTED");
    // what the renderer says it plays: from the metadata it was given, or from the stream itself
    // the metadata is longer than the other fields: a song with its album and genre does not fit
    // in 500 characters, and a document that is cut is not a document
    let didl = field_unlimited(position_info, "TrackMetaData").filter(|m| m != "NOT_IMPLEMENTED");
    let in_didl = |name: &str| {
        let doc = Document::parse(didl.as_deref()?).ok()?;
        let node = doc
            .descendants()
            .find(|n| n.is_element() && n.tag_name().name() == name)?;
        clean(node.text()?)
    };
    let (title, artist, album) = (in_didl("title"), in_didl("artist"), in_didl("album"));
    PlaybackStatus {
        position: field(position_info, "RelTime").filter(|t| is_time(t)),
        duration: field(position_info, "TrackDuration").filter(|t| is_time(t)),
        state: TransportState::parse(&state),
        uri,
        title,
        artist,
        album,
    }
}

/// A real time such as `0:03:21`; the placeholders `NOT_IMPLEMENTED` and `0:00:00` are not.
pub(super) fn is_time(text: &str) -> bool {
    text.chars()
        .all(|c| c.is_ascii_digit() || c == ':' || c == '.')
        && text.contains(':')
        && !text.trim_start_matches(['0', ':', '.']).is_empty()
}

pub(super) fn field(body: &[u8], name: &str) -> Option<String> {
    let doc = Document::parse(std::str::from_utf8(body).ok()?).ok()?;
    let node = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == name)?;
    clean(node.text()?)
}

/// Like [`field`], without the length limit of 500 characters: a list of supported formats is
/// longer. Control characters are removed.
pub(super) fn field_unlimited(body: &[u8], name: &str) -> Option<String> {
    let doc = Document::parse(std::str::from_utf8(body).ok()?).ok()?;
    let node = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == name)?;
    let text: String = node
        .text()?
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    (!text.is_empty()).then_some(text)
}

/// Removes control characters and limits the length of text from the network. Empty is `None`.
pub(super) fn clean(text: &str) -> Option<String> {
    let text: String = text
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(500)
        .collect();
    (!text.is_empty()).then_some(text)
}

/// Reads `errorCode` and `errorDescription` from a SOAP fault.
pub(super) fn parse_fault(body: &[u8]) -> Option<(u32, String)> {
    let text = std::str::from_utf8(body).ok()?;
    let doc = Document::parse(text).ok()?;
    let find = |name: &str| {
        doc.descendants()
            .find(|n| n.is_element() && n.tag_name().name() == name)
            .and_then(|n| n.text())
            .map(str::trim)
    };
    let code = find("errorCode")?.parse().ok()?;
    let description: String = find("errorDescription")
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(100)
        .collect();
    Some((code, description))
}
