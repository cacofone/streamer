//! Playback control of a media renderer through its `AVTransport` service (SOAP over HTTP).
//!
//! [`AvTransport`] sends the three actions needed to play an internet radio stream:
//! `SetAVTransportURI`, `Play` and `Stop`. The control URL comes from a device description, is
//! checked like a description location, and every value put into the XML is escaped.

use std::time::Duration;

use tokio::time::{Instant, sleep};

use roxmltree::Document;
use serde::Serialize;
use url::Url;

use super::error::DescriptionError;
use super::http::{HttpClient, RequestOptions};
use super::state::TransportState;
use super::types::{Service, ServiceKind};
use super::url::check_location;
use crate::ssdp::message::default_user_agent;
use crate::stream::TrackInfo;

const MAX_RESPONSE_BYTES: usize = 64 * 1024;

/// Why a control action failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ControlError {
    /// The service is not an `AVTransport` service.
    #[error("the service is not an AVTransport service")]
    NotAvTransport,
    /// The service is not a `ConnectionManager` service.
    #[error("the service is not a ConnectionManager service")]
    NotConnectionManager,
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
    /// The renderer did not start playing, even after asking again.
    #[error("the renderer did not start playing")]
    DidNotStart,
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

/// How long [`AvTransport::play_stream_with`] waits at each step.
#[derive(Debug, Clone, Copy)]
pub struct PlayTiming {
    /// How often the state of the renderer is read. Default 300 ms.
    pub poll: Duration,
    /// How long the renderer may take to load a new stream before `Play` is sent anyway.
    /// Default 3 s.
    pub load_timeout: Duration,
    /// How long, after each `Play`, the renderer may take to start playing (a lossless stream
    /// can take seconds to buffer). Default 8 s.
    pub start_timeout: Duration,
    /// How long the renderer may stay stopped after `Play` before `Play` is sent again.
    /// Default 1.5 s.
    pub stalled_after: Duration,
    /// How many times `Play` is sent. Default 3.
    pub attempts: u32,
}

impl Default for PlayTiming {
    fn default() -> PlayTiming {
        PlayTiming {
            poll: Duration::from_millis(300),
            load_timeout: Duration::from_secs(3),
            start_timeout: Duration::from_secs(8),
            stalled_after: Duration::from_millis(1500),
            attempts: 3,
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

    /// The metadata for the renderer, with the logo as our own copy of it that the renderer can
    /// load (see [`crate::logos`]).
    fn didl_for(&self, stream_url: &str, meta: &StreamMeta<'_>) -> String {
        let host = self.soap.url.host_str().unwrap_or_default();
        let logo = crate::logos::for_renderer(meta.logo, host.trim_matches(['[', ']']));
        let local = StreamMeta {
            logo: logo.as_deref(),
            ..*meta
        };
        didl_for_stream(stream_url, &local)
    }

    /// Tells the renderer what to play, and what to show about it: see [`StreamMeta`].
    pub async fn set_stream_meta(
        &self,
        stream_url: &str,
        meta: &StreamMeta<'_>,
    ) -> Result<(), ControlError> {
        let metadata = self.didl_for(stream_url, meta);
        let arguments = format!(
            "<InstanceID>0</InstanceID><CurrentURI>{}</CurrentURI><CurrentURIMetaData>{}</CurrentURIMetaData>",
            escape(stream_url),
            escape(&metadata)
        );
        self.instance_action("SetAVTransportURI", &arguments).await
    }

    /// Tells the renderer what to play when the track that plays has ended: the address and what
    /// to show about it (see [`StreamMeta`]). This is how a renderer that shows what it was told
    /// learns the next song of a radio stream, without the stream being started again.
    pub async fn set_next_stream_meta(
        &self,
        stream_url: &str,
        meta: &StreamMeta<'_>,
    ) -> Result<(), ControlError> {
        let metadata = self.didl_for(stream_url, meta);
        let arguments = format!(
            "<InstanceID>0</InstanceID><NextURI>{}</NextURI><NextURIMetaData>{}</NextURIMetaData>",
            escape(stream_url),
            escape(&metadata)
        );
        self.instance_action("SetNextAVTransportURI", &arguments)
            .await
    }

    /// Tells the renderer what to play. `title` and `logo` are shown on the device.
    pub async fn set_stream(
        &self,
        stream_url: &str,
        title: &str,
        logo: Option<&str>,
    ) -> Result<(), ControlError> {
        self.set_stream_typed(stream_url, title, logo, None).await
    }

    /// Like [`set_stream`](Self::set_stream), telling the renderer the MIME type of the stream.
    pub async fn set_stream_typed(
        &self,
        stream_url: &str,
        title: &str,
        logo: Option<&str>,
        mime: Option<&str>,
    ) -> Result<(), ControlError> {
        let meta = StreamMeta {
            station: title,
            logo,
            mime,
            track: None,
            audio: None,
        };
        self.set_stream_meta(stream_url, &meta).await
    }

    /// Loads a stream and plays it, and makes sure that it really plays.
    ///
    /// Sending `Play` right after `SetAVTransportURI` is a race: while the renderer is still
    /// loading (`TRANSITIONING`) it may refuse `Play` or ignore it and stay stopped. So this
    /// waits for the load to finish, sends `Play`, watches the state, and sends `Play` again if
    /// the renderer stays stopped. It fails with [`ControlError::DidNotStart`] if it never
    /// plays.
    pub async fn play_stream(
        &self,
        stream_url: &str,
        title: &str,
        logo: Option<&str>,
    ) -> Result<(), ControlError> {
        self.play_stream_with(stream_url, title, logo, PlayTiming::default())
            .await
    }

    /// Like [`play_stream`](Self::play_stream), with other waiting times.
    pub async fn play_stream_with(
        &self,
        stream_url: &str,
        title: &str,
        logo: Option<&str>,
        timing: PlayTiming,
    ) -> Result<(), ControlError> {
        self.play_stream_typed(stream_url, title, logo, None, timing)
            .await
    }

    /// Like [`play_stream_with`](Self::play_stream_with), telling the renderer the MIME type of
    /// the stream.
    pub async fn play_stream_typed(
        &self,
        stream_url: &str,
        title: &str,
        logo: Option<&str>,
        mime: Option<&str>,
        timing: PlayTiming,
    ) -> Result<(), ControlError> {
        let meta = StreamMeta {
            station: title,
            logo,
            mime,
            track: None,
            audio: None,
        };
        self.play_stream_meta(stream_url, &meta, timing).await
    }

    /// Like [`play_stream_typed`](Self::play_stream_typed), telling the renderer what to show
    /// about the stream, the song included (see [`StreamMeta`]).
    pub async fn play_stream_meta(
        &self,
        stream_url: &str,
        meta: &StreamMeta<'_>,
        timing: PlayTiming,
    ) -> Result<(), ControlError> {
        self.set_stream_meta(stream_url, meta).await?;
        // wait until the renderer has taken the new address
        let deadline = Instant::now() + timing.load_timeout;
        while Instant::now() < deadline {
            match self.state().await {
                Ok(state) if state.is_transitioning() => sleep(timing.poll).await,
                _ => break,
            }
        }
        let played = self.play_until_playing(timing).await;
        if played.is_err() {
            // do not leave the renderer loading a stream it will not play
            let _ = self.stop().await;
        }
        played
    }

    /// Sends `Play` and watches the state until the renderer plays; asks again when it stays
    /// stopped.
    pub async fn play_until_playing(&self, timing: PlayTiming) -> Result<(), ControlError> {
        for attempt in 1..=timing.attempts.max(1) {
            match self.play().await {
                Ok(()) => {}
                // 701 (transition not available): the renderer is busy, so try again
                Err(ControlError::Fault { code: 701, .. }) if attempt < timing.attempts => {
                    tracing::debug!(attempt, "Play refused: the renderer is busy");
                    sleep(timing.poll).await;
                    continue;
                }
                Err(error) => return Err(error),
            }
            let started = Instant::now();
            let mut stopped_since: Option<Instant> = None;
            while started.elapsed() < timing.start_timeout {
                sleep(timing.poll).await;
                let state = self.state().await.unwrap_or_default();
                tracing::debug!(attempt, %state, "waiting for playback");
                match state {
                    TransportState::Playing => return Ok(()),
                    TransportState::Stopped
                    | TransportState::NoMediaPresent
                    | TransportState::Paused => {
                        let since = *stopped_since.get_or_insert_with(Instant::now);
                        if since.elapsed() >= timing.stalled_after {
                            tracing::debug!(attempt, "still stopped: sending Play again");
                            break;
                        }
                    }
                    // loading or buffering: give it time
                    _ => stopped_since = None,
                }
            }
        }
        Err(ControlError::DidNotStart)
    }

    /// The transport state; [`TransportState::Unknown`] when the answer has none.
    pub async fn state(&self) -> Result<TransportState, ControlError> {
        let info = self
            .soap
            .action("GetTransportInfo", "<InstanceID>0</InstanceID>")
            .await?;
        Ok(TransportState::parse(
            &field(&info, "CurrentTransportState").unwrap_or_default(),
        ))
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

    /// Takes the renderer out of a state it is stuck in: a renderer that was given a stream it
    /// cannot play (a Samsung TV, say) stays in `TRANSITIONING`, and refuses the next `Play` as
    /// busy. This sends `Stop`, which ends it, and waits a little for the renderer to leave the
    /// state. Nothing here is an error: a renderer that does not answer is tried anyway.
    pub async fn release(&self) {
        if matches!(self.state().await, Ok(state) if state.is_transitioning()) {
            tracing::debug!("the renderer is stuck loading: stopping it");
            let _ = self.stop().await;
            for _ in 0..10 {
                sleep(Duration::from_millis(300)).await;
                if !matches!(self.state().await, Ok(state) if state.is_transitioning()) {
                    break;
                }
            }
        }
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

    /// How far into the stream the renderer is (`RelTime`), in whole seconds. `None` when it
    /// does not say, or says `0:00:00`.
    pub async fn position(&self) -> Result<Option<Duration>, ControlError> {
        let position = self
            .soap
            .action("GetPositionInfo", "<InstanceID>0</InstanceID>")
            .await?;
        Ok(field(&position, "RelTime")
            .filter(|t| is_time(t))
            .and_then(|t| parse_clock(&t)))
    }

    async fn instance_action(&self, name: &str, arguments: &str) -> Result<(), ControlError> {
        self.soap.action(name, arguments).await.map(drop)
    }
}

/// `H:MM:SS` (a fraction of a second is dropped) as a length of time.
pub fn parse_clock(text: &str) -> Option<Duration> {
    let mut seconds = 0u64;
    for part in text.trim().split(':') {
        let whole = part.split('.').next()?;
        seconds = seconds.checked_mul(60)?.checked_add(whole.parse().ok()?)?;
    }
    Some(Duration::from_secs(seconds))
}

/// A new volume: a level, or a step up or down from the current one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeChange {
    /// Set this level, 0 to 100 (above 100 is 100).
    Set(u8),
    /// Change the current level by this much.
    Step(i16),
}

impl VolumeChange {
    /// The volume after the change, kept between 0 and 100.
    pub fn apply(self, current: u8) -> u8 {
        match self {
            VolumeChange::Set(level) => level.min(100),
            VolumeChange::Step(step) => {
                u8::try_from((i16::from(current) + step).clamp(0, 100)).unwrap_or(0)
            }
        }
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

    /// Changes the volume and returns the level that was set. A step reads the current level
    /// first.
    pub async fn change_volume(&self, change: VolumeChange) -> Result<u8, ControlError> {
        let target = match change {
            VolumeChange::Set(level) => level.min(100),
            VolumeChange::Step(_) => change.apply(self.volume().await?),
        };
        self.set_volume(target).await?;
        Ok(target)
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

/// A renderer's `ConnectionManager` service: what it can play.
#[derive(Debug, Clone)]
pub struct ConnectionManager {
    soap: Soap,
}

impl ConnectionManager {
    /// Prepares control of `service`, which belongs to the device at `device_address`.
    pub fn new(service: &Service, device_address: &str) -> Result<ConnectionManager, ControlError> {
        let soap = Soap::new(
            service,
            ServiceKind::ConnectionManager,
            ControlError::NotConnectionManager,
            device_address,
        )?;
        Ok(ConnectionManager { soap })
    }

    /// The MIME types the renderer says it can play, in lowercase and without parameters
    /// (`audio/flac`), each once.
    pub async fn supported_types(&self) -> Result<Vec<String>, ControlError> {
        let body = self.soap.action("GetProtocolInfo", "").await?;
        let sink = field_unlimited(&body, "Sink").ok_or(ControlError::BadAnswer)?;
        Ok(parse_sink(&sink))
    }
}

/// The MIME types in a `Sink` value: `http-get:*:audio/flac:*,http-get:*:audio/mpeg:*`.
pub fn parse_sink(sink: &str) -> Vec<String> {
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
pub fn parse_status(transport_info: &[u8], position_info: &[u8]) -> PlaybackStatus {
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

/// Like [`field`], without the length limit of 500 characters: a list of supported formats is
/// longer. Control characters are removed.
fn field_unlimited(body: &[u8], name: &str) -> Option<String> {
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
    didl_for_radio_typed(stream_url, title, logo, None)
}

/// Like [`didl_for_radio`], with the MIME type of the stream when it is known. Without it the
/// type is left open (`*`), which most renderers accept.
pub fn didl_for_radio_typed(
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
    /// The format of the audio, for a renderer that shows it (HEOS does).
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
pub fn didl_for_stream(stream_url: &str, meta: &StreamMeta<'_>) -> String {
    let mime = meta.mime.map_or_else(|| "*".to_string(), escape);
    let audio = meta.audio.map(AudioInfo::attributes).unwrap_or_default();
    // Denon and Marantz renderers (HEOS) show "PCM 24-bit 192 kHz" from this entry, which they
    // add themselves to a stream they start but not to one they are given as the next stream
    let denon = meta.audio.map_or(String::new(), |_| {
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
<res protocolInfo=\"http-get:*:{mime}:*\"{audio}>{}</res>{denon}</item></DIDL-Lite>",
        escape(stream_url)
    )
}

/// A date for DIDL-Lite, which wants `YYYY-MM-DD`: a year alone is the first of January, and
/// what is not a date at all is left out.
fn didl_date(date: &str) -> Option<String> {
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
        assert_eq!(status.state, TransportState::Playing);
        assert_eq!(status.uri.as_deref(), Some("http://x/s"));
        assert_eq!(status.title.as_deref(), Some("Jazz & Soul"));
    }

    #[test]
    fn the_supported_types_are_read_from_the_sink() {
        let sink = "http-get:*:audio/mpeg:*,http-get:*:audio/L16;rate=44100;channels=2:*,\
http-get:*:audio/FLAC:*,http-get:*:audio/flac:*,junk";
        assert_eq!(
            parse_sink(sink),
            ["audio/mpeg", "audio/l16", "audio/flac"],
            "lowercase, without parameters, each once"
        );
        assert!(parse_sink("").is_empty());
    }

    #[test]
    fn the_stream_type_goes_into_the_metadata() {
        let typed = didl_for_radio_typed("http://x/s", "T", None, Some("audio/flac"));
        assert!(typed.contains("protocolInfo=\"http-get:*:audio/flac:*\""));
        assert!(didl_for_radio("http://x/s", "T", None).contains("http-get:*:*:*"));
        // a hostile type cannot break out of the attribute
        let evil = didl_for_radio_typed("http://x/s", "T", None, Some("\"><x/>"));
        assert!(Document::parse(&evil).is_ok());
    }

    fn song() -> TrackInfo {
        TrackInfo {
            artist: Some("Thompson Twins".to_string()),
            title: Some("Hold Me Now".to_string()),
            album: Some("Greatest Hits".to_string()),
            date: Some("1996".to_string()),
            genre: Some("Pop Rock".to_string()),
        }
    }

    fn element<'a>(doc: &'a Document, name: &str) -> Option<&'a str> {
        doc.descendants()
            .find(|n| n.is_element() && n.tag_name().name() == name)
            .and_then(|n| n.text())
    }

    #[test]
    fn the_format_of_the_audio_is_told_in_the_res_when_it_is_known() {
        let meta = StreamMeta {
            station: "Radio Calico",
            logo: None,
            mime: Some("audio/wav"),
            track: None,
            audio: Some(AudioInfo {
                sample_rate: 192_000,
                bits: 24,
                channels: 2,
            }),
        };
        let didl = didl_for_stream("http://x/stream.wav", &meta);
        let doc = Document::parse(&didl).expect("well formed");
        let res = doc
            .descendants()
            .find(|n| n.has_tag_name("res"))
            .expect("a res");
        assert_eq!(res.attribute("sampleFrequency"), Some("192000"));
        assert_eq!(res.attribute("bitsPerSample"), Some("24"));
        assert_eq!(res.attribute("nrAudioChannels"), Some("2"));
        // bytes per second: 192000 * 3 * 2
        assert_eq!(res.attribute("bitrate"), Some("1152000"));
        assert_eq!(
            res.attribute("protocolInfo"),
            Some("http-get:*:audio/wav:*")
        );
        // without it, the res has only the protocol
        let plain = didl_for_stream(
            "http://x/stream.wav",
            &StreamMeta {
                audio: None,
                ..meta
            },
        );
        assert!(!plain.contains("sampleFrequency"));
        assert!(!plain.contains("audioFormat"));
        // the Denon entry that HEOS shows the format from
        assert!(didl.contains(r#"<desc id="audioFormat""#));
        assert!(didl.contains(">PCM</desc>"));
    }

    #[test]
    fn the_song_is_told_to_the_renderer_with_the_station() {
        let track = song();
        let meta = StreamMeta {
            station: "Radio Calico",
            logo: Some("http://example.org/logo.png"),
            mime: Some("audio/flac"),
            track: Some(&track),
            audio: None,
        };
        let didl = didl_for_stream("http://x/s.flac", &meta);
        let doc = Document::parse(&didl).expect("well formed");
        assert_eq!(element(&doc, "title"), Some("Hold Me Now"));
        assert_eq!(element(&doc, "artist"), Some("Thompson Twins"));
        assert_eq!(element(&doc, "creator"), Some("Thompson Twins"));
        assert_eq!(element(&doc, "album"), Some("Greatest Hits"));
        assert_eq!(
            element(&doc, "date"),
            Some("1996-01-01"),
            "DIDL-Lite wants a full date"
        );
        assert_eq!(element(&doc, "genre"), Some("Pop Rock"));
        assert_eq!(
            element(&doc, "albumArtURI"),
            Some("http://example.org/logo.png")
        );
        assert!(didl.contains("http-get:*:audio/flac:*"));
    }

    #[test]
    fn without_a_song_the_station_is_what_is_told() {
        let meta = StreamMeta {
            station: "Radio Calico",
            ..StreamMeta::default()
        };
        let didl = didl_for_stream("http://x/s", &meta);
        let doc = Document::parse(&didl).unwrap();
        assert_eq!(element(&doc, "title"), Some("Radio Calico"));
        assert_eq!(element(&doc, "artist"), None);
        assert_eq!(element(&doc, "album"), None);
        // an empty song is no song
        let empty = TrackInfo::default();
        let meta = StreamMeta {
            station: "Radio Calico",
            track: Some(&empty),
            ..StreamMeta::default()
        };
        assert_eq!(didl_for_stream("http://x/s", &meta), didl);
    }

    #[test]
    fn what_the_station_does_not_say_is_filled_in_from_the_station() {
        // a station that puts it all in the title: no artist, no album
        let track = TrackInfo {
            title: Some("Three Days Grace - Break".to_string()),
            ..TrackInfo::default()
        };
        let meta = StreamMeta {
            station: "BDPST Rock",
            track: Some(&track),
            ..StreamMeta::default()
        };
        let doc_text = didl_for_stream("http://x/s", &meta);
        let doc = Document::parse(&doc_text).unwrap();
        assert_eq!(element(&doc, "title"), Some("Three Days Grace - Break"));
        assert_eq!(element(&doc, "artist"), None);
        assert_eq!(
            element(&doc, "album"),
            Some("BDPST Rock"),
            "so the station still shows"
        );
        assert_eq!(element(&doc, "date"), None);
    }

    #[test]
    fn a_song_cannot_break_out_of_the_metadata() {
        let track = TrackInfo {
            artist: Some("</upnp:artist><evil/>".to_string()),
            title: Some("a & b <c>".to_string()),
            album: Some("\"quoted\"".to_string()),
            ..TrackInfo::default()
        };
        let meta = StreamMeta {
            station: "S",
            track: Some(&track),
            ..StreamMeta::default()
        };
        let didl = didl_for_stream("http://x/s?a=1&b=2", &meta);
        let doc = Document::parse(&didl).expect("still well formed");
        assert!(!didl.contains("<evil/>"));
        assert_eq!(element(&doc, "title"), Some("a & b <c>"));
    }

    #[test]
    fn dates_are_made_into_dates_and_other_text_is_left_out() {
        assert_eq!(didl_date("1996").as_deref(), Some("1996-01-01"));
        assert_eq!(didl_date("2021-05-17").as_deref(), Some("2021-05-17"));
        assert_eq!(didl_date(" 1996 ").as_deref(), Some("1996-01-01"));
        for bad in ["", "96", "02/2022", "1996-5-1", "last year", "19960"] {
            assert_eq!(didl_date(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_artist_and_album_that_a_renderer_reports_are_read() {
        let info = br#"<s:Envelope xmlns:s="x"><s:Body><u:R xmlns:u="y"><CurrentTransportState>PLAYING</CurrentTransportState></u:R></s:Body></s:Envelope>"#;
        let track = song();
        let meta = StreamMeta {
            station: "Radio Calico",
            track: Some(&track),
            ..StreamMeta::default()
        };
        let didl = escape(&didl_for_stream("http://x/s", &meta));
        let position = format!(
            r#"<s:Envelope xmlns:s="x"><s:Body><u:R xmlns:u="y"><TrackURI>http://x/s</TrackURI><TrackMetaData>{didl}</TrackMetaData></u:R></s:Body></s:Envelope>"#
        );
        let status = parse_status(info, position.as_bytes());
        assert_eq!(status.title.as_deref(), Some("Hold Me Now"));
        assert_eq!(status.artist.as_deref(), Some("Thompson Twins"));
        assert_eq!(status.album.as_deref(), Some("Greatest Hits"));
        // a renderer that says nothing about them
        let status = parse_status(info, b"");
        assert_eq!((status.artist, status.album), (None, None));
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
    fn volume_changes_stay_in_range() {
        assert_eq!(VolumeChange::Step(5).apply(98), 100);
        assert_eq!(VolumeChange::Step(-5).apply(3), 0);
        assert_eq!(VolumeChange::Set(30).apply(80), 30);
        assert_eq!(VolumeChange::Set(130).apply(80), 100);
    }

    #[test]
    fn a_missing_answer_gives_unknown() {
        let status = parse_status(b"", b"");
        assert_eq!(status.state, TransportState::Unknown);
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
