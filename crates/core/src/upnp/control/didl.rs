//! Writing what a renderer is sent: the SOAP envelope and the DIDL-Lite metadata of a stream.

use super::*;

/// The SOAP request for one action.
pub(crate) fn soap_envelope(service_type: &str, action: &str, arguments: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\">\
<s:Body><u:{action} xmlns:u=\"{}\">{arguments}</u:{action}></s:Body></s:Envelope>",
        escape(service_type)
    )
}

/// DIDL-Lite metadata that describes a radio stream.
#[cfg(test)]
pub(crate) fn didl_for_radio(stream_url: &str, title: &str, logo: Option<&str>) -> String {
    didl_for_radio_typed(stream_url, title, logo, None)
}

/// Like [`didl_for_radio`], with the MIME type of the stream when it is known. Without it the
/// type is left open (`*`), which most renderers accept.
#[cfg(test)]
pub(crate) fn didl_for_radio_typed(
    stream_url: &str,
    title: &str,
    logo: Option<&str>,
    mime: Option<&str>,
) -> String {
    let mime = mime.map_or_else(|| "*".to_string(), escape);
    let art = logo
        .map(|l| format!("<upnp:albumArtURI>{}</upnp:albumArtURI>", escape(l)))
        .unwrap_or_default();
    format!(
        "<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" \
xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\">\
<item id=\"0\" parentID=\"-1\" restricted=\"1\"><dc:title>{}</dc:title>\
<upnp:class>object.item.audioItem.audioBroadcast</upnp:class>{art}\
<res protocolInfo=\"http-get:*:{mime}:*\">{}</res></item></DIDL-Lite>",
        escape(title),
        escape(stream_url)
    )
}

/// What a renderer is told to show about a stream.
#[derive(Debug, Clone, Copy, Default)]
pub struct StreamMeta<'a> {
    /// The name of the station.
    pub station: &'a str,
    /// The address of the station's logo.
    pub logo: Option<&'a str>,
    /// The MIME type of the stream, when it is known.
    pub mime: Option<&'a str>,
    /// The song that plays, when the station said what it is. The renderer shows the song's
    /// title and artist; the album falls back to the name of the station, so that this still
    /// says where the song is from.
    pub track: Option<&'a TrackInfo>,
    /// The format of the audio, for a renderer that shows it (some do).
    pub audio: Option<AudioInfo>,
}

/// The format of the audio of a stream, as a renderer is told it in the `res` of the metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioInfo {
    /// Samples per second.
    pub sample_rate: u32,
    /// Bits per sample.
    pub bits: u16,
    /// Number of channels.
    pub channels: u16,
}

impl AudioInfo {
    /// The attributes of a `res` element that say it: the bit rate is in bytes per second, as
    /// the standard has it.
    fn attributes(self) -> String {
        let bytes =
            u64::from(self.sample_rate) * u64::from(self.bits) / 8 * u64::from(self.channels);
        format!(
            " bitrate=\"{bytes}\" sampleFrequency=\"{}\" bitsPerSample=\"{}\" nrAudioChannels=\"{}\"",
            self.sample_rate, self.bits, self.channels
        )
    }
}

/// DIDL-Lite metadata for a stream: the station, and the song when it is known.
pub(crate) fn didl_for_stream(stream_url: &str, meta: &StreamMeta<'_>) -> String {
    let mime = meta.mime.map_or_else(|| "*".to_string(), escape);
    // the relay's stream (the only one that is told its audio) is live: the same value that its
    // response carries, so that a renderer does not probe it as if it could seek
    let features = if meta.audio.is_some() {
        crate::stream::wavrelay::LIVE_FEATURES
    } else {
        "*"
    };
    let audio = meta.audio.map(AudioInfo::attributes).unwrap_or_default();
    // Some renderers show "PCM 24-bit 192 kHz" from this entry, which they
    // add themselves to a stream they start but not to one they are given as the next stream
    let vendor_desc = meta.audio.map_or(String::new(), |_| {
        "<desc id=\"audioFormat\" nameSpace=\"urn:schemas-denon-com:metadata/\" \
xmlns:aios=\"urn:schemas-denon-com:metadata/\">PCM</desc>"
            .to_string()
    });
    let element = |name: &str, value: &str| format!("<{name}>{}</{name}>", escape(value));
    let track = meta.track.filter(|t| !t.is_empty());
    let mut fields = String::new();
    // the title is the song's title; when the station gives none, the station's own name
    let title = track
        .and_then(|t| t.title.as_deref())
        .unwrap_or(meta.station);
    fields.push_str(&element("dc:title", title));
    if let Some(track) = track {
        if let Some(artist) = &track.artist {
            fields.push_str(&element("upnp:artist", artist));
            fields.push_str(&element("dc:creator", artist));
        }
        // the album, or else the station: it stays visible what the song is played on
        let album = track.album.as_deref().unwrap_or(meta.station);
        fields.push_str(&element("upnp:album", album));
        if let Some(date) = track.date.as_deref().and_then(didl_date) {
            fields.push_str(&element("dc:date", &date));
        }
        if let Some(genre) = &track.genre {
            fields.push_str(&element("upnp:genre", genre));
        }
    }
    if let Some(logo) = meta.logo {
        fields.push_str(&element("upnp:albumArtURI", logo));
    }
    format!(
        "<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" \
xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\">\
<item id=\"0\" parentID=\"-1\" restricted=\"1\">{fields}\
<upnp:class>object.item.audioItem.audioBroadcast</upnp:class>\
<res protocolInfo=\"http-get:*:{mime}:{features}\"{audio}>{}</res>{vendor_desc}</item></DIDL-Lite>",
        escape(stream_url)
    )
}

/// A date for DIDL-Lite, which wants `YYYY-MM-DD`: a year alone is the first of January, and
/// what is not a date at all is left out.
pub(super) fn didl_date(date: &str) -> Option<String> {
    let date = date.trim();
    let digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    match date.len() {
        4 if digits(date) => Some(format!("{date}-01-01")),
        10 if date.as_bytes()[4] == b'-'
            && date.as_bytes()[7] == b'-'
            && digits(&date[..4])
            && digits(&date[5..7])
            && digits(&date[8..]) =>
        {
            Some(date.to_string())
        }
        _ => None,
    }
}

/// Escapes text for use in XML content or attribute values.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}
