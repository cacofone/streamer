//! Playback control of a media renderer through its `AVTransport` service (SOAP over HTTP).
//!
//! [`AvTransport`] sends the three actions needed to play an internet radio stream:
//! `SetAVTransportURI`, `Play` and `Stop`. The control URL comes from a device description, is
//! checked like a description location, and every value put into the XML is escaped.

use std::time::Duration;

use roxmltree::Document;
use serde::Serialize;
use url::Url;

use super::error::DescriptionError;
use super::http::{HttpClient, RequestOptions};
use super::types::{Service, ServiceKind};
use super::url::check_location;
use crate::ssdp::message::default_user_agent;

const MAX_RESPONSE_BYTES: usize = 64 * 1024;

/// Why a control action failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ControlError {
    /// The service is not an `AVTransport` service.
    #[error("the service is not an AVTransport service")]
    NotAvTransport,
    /// The service is not a `RenderingControl` service.
    #[error("the service is not a RenderingControl service")]
    NotRenderingControl,
    /// The device answered, but without the value that was asked for.
    #[error("the answer of the device is not understood")]
    BadAnswer,
    /// The request could not be sent or the answer not read.
    #[error(transparent)]
    Transport(#[from] DescriptionError),
    /// The device refused the action with a UPnP error.
    #[error("the device refused the action (UPnP error {code}{})", describe(.description))]
    Fault {
        /// The UPnP error code, for example 714 (illegal MIME type) or 701 (transition not available).
        code: u32,
        /// The description sent by the device, cleaned and shortened.
        description: String,
    },
    /// The device answered with an unexpected HTTP status.
    #[error("HTTP status {0}")]
    Status(u16),
}

fn describe(description: &str) -> String {
    if description.is_empty() {
        String::new()
    } else {
        format!(": {description}")
    }
}

/// The SOAP connection to one service: shared by [`AvTransport`] and [`RenderingControl`].
#[derive(Debug, Clone)]
struct Soap {
    http: HttpClient,
    url: Url,
    service_type: String,
    timeout: Duration,
}

impl Soap {
    fn new(
        service: &Service,
        wanted: ServiceKind,
        error: ControlError,
        device_address: &str,
    ) -> Result<Soap, ControlError> {
        if service.kind != wanted {
            return Err(error);
        }
        let url = check_location(&service.control_url, device_address, false)?;
        Ok(Soap {
            http: HttpClient::new(Duration::from_secs(3)),
            url,
            service_type: service.service_type.clone(),
            timeout: Duration::from_secs(10),
        })
    }

    async fn action(&self, name: &str, arguments: &str) -> Result<Vec<u8>, ControlError> {
        let body = soap_envelope(&self.service_type, name, arguments);
        let soap_action = format!("\"{}#{name}\"", self.service_type);
        let options = RequestOptions {
            total_timeout: self.timeout,
            max_body_bytes: MAX_RESPONSE_BYTES,
            read_error_bodies: true,
        };
        let response = self
            .http
            .request(
                "POST",
                &self.url,
                &[
                    ("user-agent", &default_user_agent()),
                    ("content-type", "text/xml; charset=\"utf-8\""),
                    ("soapaction", &soap_action),
                ],
                body.into_bytes(),
                &options,
            )
            .await?;
        match response.status {
            200..=299 => Ok(response.body),
            _ => match parse_fault(&response.body) {
                Some((code, description)) => Err(ControlError::Fault { code, description }),
                None => Err(ControlError::Status(response.status)),
            },
        }
    }
}

/// A renderer's `AVTransport` service.
#[derive(Debug, Clone)]
pub struct AvTransport {
    soap: Soap,
}

impl AvTransport {
    /// Prepares control of `service`, which belongs to the device at `device_address`.
    pub fn new(service: &Service, device_address: &str) -> Result<AvTransport, ControlError> {
        let soap = Soap::new(
            service,
            ServiceKind::AVTransport,
            ControlError::NotAvTransport,
            device_address,
        )?;
        Ok(AvTransport { soap })
    }

    /// Tells the renderer what to play. `title` and `logo` are shown on the device.
    pub async fn set_stream(
        &self,
        stream_url: &str,
        title: &str,
        logo: Option<&str>,
    ) -> Result<(), ControlError> {
        let metadata = didl_for_radio(stream_url, title, logo);
        let arguments = format!(
            "<InstanceID>0</InstanceID><CurrentURI>{}</CurrentURI><CurrentURIMetaData>{}</CurrentURIMetaData>",
            escape(stream_url),
            escape(&metadata)
        );
        self.instance_action("SetAVTransportURI", &arguments).await
    }

    /// Starts playing, or resumes after a pause.
    pub async fn play(&self) -> Result<(), ControlError> {
        self.instance_action("Play", "<InstanceID>0</InstanceID><Speed>1</Speed>")
            .await
    }

    /// Pauses playing.
    pub async fn pause(&self) -> Result<(), ControlError> {
        self.instance_action("Pause", "<InstanceID>0</InstanceID>")
            .await
    }

    /// Stops playing.
    pub async fn stop(&self) -> Result<(), ControlError> {
        self.instance_action("Stop", "<InstanceID>0</InstanceID>")
            .await
    }

    /// Skips to the next track of the renderer's queue.
    pub async fn next(&self) -> Result<(), ControlError> {
        self.instance_action("Next", "<InstanceID>0</InstanceID>")
            .await
    }

    /// Goes back to the previous track of the renderer's queue.
    pub async fn previous(&self) -> Result<(), ControlError> {
        self.instance_action("Previous", "<InstanceID>0</InstanceID>")
            .await
    }

    /// Jumps to a position in the current track, in seconds from its start.
    pub async fn seek(&self, seconds: u32) -> Result<(), ControlError> {
        let arguments = format!(
            "<InstanceID>0</InstanceID><Unit>REL_TIME</Unit><Target>{}</Target>",
            format_time(seconds)
        );
        self.instance_action("Seek", &arguments).await
    }

    /// What the renderer is doing and what it is playing.
    pub async fn status(&self) -> Result<PlaybackStatus, ControlError> {
        let info = self
            .soap
            .action("GetTransportInfo", "<InstanceID>0</InstanceID>")
            .await?;
        let position = self
            .soap
            .action("GetPositionInfo", "<InstanceID>0</InstanceID>")
            .await?;
        Ok(parse_status(&info, &position))
    }

    async fn instance_action(&self, name: &str, arguments: &str) -> Result<(), ControlError> {
        self.soap.action(name, arguments).await.map(drop)
    }
}

/// A renderer's `RenderingControl` service: volume and mute.
#[derive(Debug, Clone)]
pub struct RenderingControl {
    soap: Soap,
}

impl RenderingControl {
    /// Prepares control of `service`, which belongs to the device at `device_address`.
    pub fn new(service: &Service, device_address: &str) -> Result<RenderingControl, ControlError> {
        let soap = Soap::new(
            service,
            ServiceKind::RenderingControl,
            ControlError::NotRenderingControl,
            device_address,
        )?;
        Ok(RenderingControl { soap })
    }

    /// The volume, 0 to 100.
    pub async fn volume(&self) -> Result<u8, ControlError> {
        let body = self
            .soap
            .action(
                "GetVolume",
                "<InstanceID>0</InstanceID><Channel>Master</Channel>",
            )
            .await?;
        field(&body, "CurrentVolume")
            .and_then(|v| v.parse::<u32>().ok())
            .map(|v| u8::try_from(v.min(100)).unwrap_or(100))
            .ok_or(ControlError::BadAnswer)
    }

    /// Sets the volume; values above 100 are set to 100.
    pub async fn set_volume(&self, volume: u8) -> Result<(), ControlError> {
        let arguments = format!(
            "<InstanceID>0</InstanceID><Channel>Master</Channel><DesiredVolume>{}</DesiredVolume>",
            volume.min(100)
        );
        self.soap.action("SetVolume", &arguments).await.map(drop)
    }

    /// Whether the renderer is muted.
    pub async fn muted(&self) -> Result<bool, ControlError> {
        let body = self
            .soap
            .action(
                "GetMute",
                "<InstanceID>0</InstanceID><Channel>Master</Channel>",
            )
            .await?;
        match field(&body, "CurrentMute").as_deref() {
            Some("1" | "true" | "True") => Ok(true),
            Some("0" | "false" | "False") => Ok(false),
            _ => Err(ControlError::BadAnswer),
        }
    }

    /// Mutes or unmutes.
    pub async fn set_muted(&self, muted: bool) -> Result<(), ControlError> {
        let arguments = format!(
            "<InstanceID>0</InstanceID><Channel>Master</Channel><DesiredMute>{}</DesiredMute>",
            u8::from(muted)
        );
        self.soap.action("SetMute", &arguments).await.map(drop)
    }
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
    /// `PLAYING`, `STOPPED`, `PAUSED_PLAYBACK`, `TRANSITIONING`, `NO_MEDIA_PRESENT` or another
    /// value the device sends (cleaned and shortened).
    pub state: String,
    /// The URL being played, if the device reports one.
    pub uri: Option<String>,
    /// The title from the device's metadata, if any.
    pub title: Option<String>,
    /// How far into the track, as `H:MM:SS`, if the device reports it.
    pub position: Option<String>,
    /// The length of the track, as `H:MM:SS`; `None` for a live stream or when unknown.
    pub duration: Option<String>,
}

/// Reads the answers of `GetTransportInfo` and `GetPositionInfo`.
pub fn parse_status(transport_info: &[u8], position_info: &[u8]) -> PlaybackStatus {
    let state = field(transport_info, "CurrentTransportState").unwrap_or_default();
    let uri = field(position_info, "TrackURI").filter(|u| u != "NOT_IMPLEMENTED");
    let title = field(position_info, "TrackMetaData")
        .filter(|m| m != "NOT_IMPLEMENTED")
        .and_then(|didl| {
            let doc = Document::parse(&didl).ok()?;
            let node = doc
                .descendants()
                .find(|n| n.is_element() && n.tag_name().name() == "title")?;
            clean(node.text()?)
        });
    PlaybackStatus {
        position: field(position_info, "RelTime").filter(|t| is_time(t)),
        duration: field(position_info, "TrackDuration").filter(|t| is_time(t)),
        state: if state.is_empty() {
            "UNKNOWN".to_string()
        } else {
            state
        },
        uri,
        title,
    }
}

/// A real time such as `0:03:21`; the placeholders `NOT_IMPLEMENTED` and `0:00:00` are not.
fn is_time(text: &str) -> bool {
    text.chars()
        .all(|c| c.is_ascii_digit() || c == ':' || c == '.')
        && text.contains(':')
        && !text.trim_start_matches(['0', ':', '.']).is_empty()
}

fn field(body: &[u8], name: &str) -> Option<String> {
    let doc = Document::parse(std::str::from_utf8(body).ok()?).ok()?;
    let node = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == name)?;
    clean(node.text()?)
}

/// Removes control characters and limits the length of text from the network. Empty is `None`.
fn clean(text: &str) -> Option<String> {
    let text: String = text
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(500)
        .collect();
    (!text.is_empty()).then_some(text)
}

/// The SOAP request for one action.
pub fn soap_envelope(service_type: &str, action: &str, arguments: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\">\
<s:Body><u:{action} xmlns:u=\"{}\">{arguments}</u:{action}></s:Body></s:Envelope>",
        escape(service_type)
    )
}

/// DIDL-Lite metadata that describes a radio stream.
pub fn didl_for_radio(stream_url: &str, title: &str, logo: Option<&str>) -> String {
    let art = logo
        .map(|l| format!("<upnp:albumArtURI>{}</upnp:albumArtURI>", escape(l)))
        .unwrap_or_default();
    format!(
        "<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" \
xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\">\
<item id=\"0\" parentID=\"-1\" restricted=\"1\"><dc:title>{}</dc:title>\
<upnp:class>object.item.audioItem.audioBroadcast</upnp:class>{art}\
<res protocolInfo=\"http-get:*:*:*\">{}</res></item></DIDL-Lite>",
        escape(title),
        escape(stream_url)
    )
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

/// Reads `errorCode` and `errorDescription` from a SOAP fault.
fn parse_fault(body: &[u8]) -> Option<(u32, String)> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_markup() {
        assert_eq!(escape("a<b>&\"'"), "a&lt;b&gt;&amp;&quot;&apos;");
    }

    #[test]
    fn titles_cannot_break_out_of_the_metadata() {
        let didl = didl_for_radio("http://x/y?a=1&b=2", "</dc:title><evil/>", None);
        assert!(Document::parse(&didl).is_ok());
        assert!(!didl.contains("<evil/>"));
    }

    #[test]
    fn the_envelope_is_well_formed() {
        let xml = soap_envelope(
            "urn:schemas-upnp-org:service:AVTransport:1",
            "Play",
            "<InstanceID>0</InstanceID>",
        );
        assert!(Document::parse(&xml).is_ok());
    }

    #[test]
    fn reads_the_status() {
        let info = br#"<s:Envelope xmlns:s="x"><s:Body><u:GetTransportInfoResponse xmlns:u="y"><CurrentTransportState>PLAYING</CurrentTransportState></u:GetTransportInfoResponse></s:Body></s:Envelope>"#;
        let didl = escape(&didl_for_radio("http://x/s", "Jazz & Soul", None));
        let position = format!(
            r#"<s:Envelope xmlns:s="x"><s:Body><u:GetPositionInfoResponse xmlns:u="y"><TrackURI>http://x/s</TrackURI><TrackMetaData>{didl}</TrackMetaData></u:GetPositionInfoResponse></s:Body></s:Envelope>"#
        );
        let status = parse_status(info, position.as_bytes());
        assert_eq!(status.state, "PLAYING");
        assert_eq!(status.uri.as_deref(), Some("http://x/s"));
        assert_eq!(status.title.as_deref(), Some("Jazz & Soul"));
    }

    #[test]
    fn formats_seek_times() {
        assert_eq!(format_time(0), "0:00:00");
        assert_eq!(format_time(75), "0:01:15");
        assert_eq!(format_time(3725), "1:02:05");
    }

    #[test]
    fn placeholder_times_are_not_times() {
        assert!(is_time("0:03:21"));
        assert!(!is_time("0:00:00"));
        assert!(!is_time("NOT_IMPLEMENTED"));
    }

    #[test]
    fn a_missing_answer_gives_unknown() {
        let status = parse_status(b"", b"");
        assert_eq!(status.state, "UNKNOWN");
        assert_eq!((status.uri, status.title), (None, None));
    }

    #[test]
    fn reads_a_fault() {
        let body = br#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><s:Fault><detail>
<UPnPError xmlns="urn:schemas-upnp-org:control-1-0"><errorCode>714</errorCode><errorDescription>Illegal MIME-type</errorDescription></UPnPError>
</detail></s:Fault></s:Body></s:Envelope>"#;
        assert_eq!(
            parse_fault(body),
            Some((714, "Illegal MIME-type".to_string()))
        );
        assert_eq!(parse_fault(b"not xml"), None);
    }
}
