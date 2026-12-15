//! Playback control of a media renderer through its `AVTransport` service (SOAP over HTTP).
//!
//! [`AvTransport`] sends the three actions needed to play an internet radio stream:
//! `SetAVTransportURI`, `Play` and `Stop`. The control URL comes from a device description, is
//! checked like a description location, and every value put into the XML is escaped.

use std::sync::Arc;
use std::time::Duration;

use url::Url;

use super::error::DescriptionError;

use super::http::{HttpClient, RequestOptions};

use super::local::LocalControl;

use super::attempt::{Failure, attempt};

use super::state::TransportState;

use crate::budget::Budget;

use crate::stream::wavrelay::Meter;

use super::types::{Service, ServiceKind};

use super::url::check_location;

use crate::ssdp::message::default_user_agent;

use crate::stream::TrackInfo;

mod answer;
mod didl;

pub use answer::{PlaybackStatus, format_time};
use answer::{field, field_unlimited, is_time, parse_fault};
pub(crate) use answer::{parse_clock, parse_sink, parse_status};
pub use didl::{AudioInfo, StreamMeta, escape};
#[cfg(test)]
pub(crate) use didl::{didl_for_radio, didl_for_radio_typed};
pub(crate) use didl::{didl_for_stream, soap_envelope};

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
    /// The renderer never asked for the stream (relay), or never played it (direct).
    #[error("the renderer did not take the stream")]
    Stuck,
    /// The renderer took the stream and did not play it.
    #[error("the renderer would not play the stream")]
    Refused,
    /// The device answered with an unexpected HTTP status.
    #[error("HTTP status {0}")]
    Status(u16),
}

impl ControlError {
    /// 701 (transition not available) and 705 (transport locked): the renderer is still busy.
    pub(crate) fn is_busy(&self) -> bool {
        matches!(
            self,
            ControlError::Fault {
                code: 701 | 705,
                ..
            }
        )
    }

    /// The device did not answer in time.
    pub(crate) fn is_timeout(&self) -> bool {
        matches!(self, ControlError::Transport(DescriptionError::Timeout))
    }
}

/// How long one call to the renderer may take during a start.
pub(crate) const CALL: Duration = Duration::from_secs(1);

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
    /// Set for a device of this computer: it answers in the process, and nothing is sent.
    local: Option<Arc<dyn LocalControl>>,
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
            local: None,
        })
    }

    /// The connection to a device in this process. The address is a dummy: it is only there for
    /// what is built from it (the logo's address, the host of the device).
    #[allow(clippy::expect_used)] // a fixed address always parses
    fn local(handler: Arc<dyn LocalControl>) -> Soap {
        Soap {
            http: HttpClient::new(Duration::from_secs(3)),
            url: Url::parse("http://127.0.0.1/").expect("a fixed address is valid"),
            service_type: String::new(),
            timeout: Duration::from_secs(10),
            local: Some(handler),
        }
    }

    async fn action(&self, name: &str, arguments: &str) -> Result<Vec<u8>, ControlError> {
        self.action_within(name, arguments, self.timeout).await
    }

    async fn action_within(
        &self,
        name: &str,
        arguments: &str,
        timeout: Duration,
    ) -> Result<Vec<u8>, ControlError> {
        if let Some(local) = &self.local {
            return match tokio::time::timeout(timeout, local.action(name, arguments)).await {
                Ok(answer) => answer,
                Err(_) => Err(ControlError::Transport(DescriptionError::Timeout)),
            };
        }
        let body = soap_envelope(&self.service_type, name, arguments);
        let soap_action = format!("\"{}#{name}\"", self.service_type);
        let options = RequestOptions {
            total_timeout: timeout,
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

    /// The AvTransport of a device in this process, which answers the actions itself.
    pub fn local(handler: Arc<dyn LocalControl>) -> AvTransport {
        AvTransport {
            soap: Soap::local(handler),
        }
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

    /// Tells the renderer what to play, and what to show about it: see [`StreamMeta`]. The
    /// call may take `within`.
    pub(crate) async fn set_stream_meta_within(
        &self,
        stream_url: &str,
        meta: &StreamMeta<'_>,
        within: Duration,
    ) -> Result<(), ControlError> {
        let metadata = self.didl_for(stream_url, meta);
        let arguments = format!(
            "<InstanceID>0</InstanceID><CurrentURI>{}</CurrentURI><CurrentURIMetaData>{}</CurrentURIMetaData>",
            escape(stream_url),
            escape(&metadata)
        );
        self.soap
            .action_within("SetAVTransportURI", &arguments, within)
            .await
            .map(drop)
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

    /// Loads a stream and plays it, and makes sure that it really plays, within one start
    /// budget (see [`crate::budget`]). The renderer fetches the stream itself.
    pub async fn play_stream(
        &self,
        stream_url: &str,
        title: &str,
        logo: Option<&str>,
    ) -> Result<(), ControlError> {
        let meta = StreamMeta {
            station: title,
            logo,
            mime: None,
            track: None,
            audio: None,
        };
        self.start_stream(stream_url, &meta, None, Budget::start())
            .await
    }

    /// One attempt to start a stream, telling the renderer what to show about it (see
    /// [`StreamMeta`]). With the `relay` meter the renderer's connection to the relay is
    /// watched. When it fails, `Stop` is sent without waiting for its answer, so that the
    /// renderer is not left loading a stream it will not play.
    pub(crate) async fn start_stream(
        &self,
        stream_url: &str,
        meta: &StreamMeta<'_>,
        relay: Option<Meter>,
        budget: Budget,
    ) -> Result<(), ControlError> {
        let played = attempt(self, stream_url, meta, relay, budget).await;
        self.stop_after(played).map_err(ControlError::from)
    }

    /// Passes `result` on; after a failure, sends `Stop` in the background.
    pub(crate) fn stop_after<T>(&self, result: Result<T, Failure>) -> Result<T, Failure> {
        if result.is_err() {
            self.stop_in_background();
        }
        result
    }

    /// Sends `Stop` without waiting for its answer.
    pub(crate) fn stop_in_background(&self) {
        let transport = self.clone();
        tokio::spawn(async move {
            let _ = transport.stop_within(CALL).await;
        });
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

    /// Like [`state`](Self::state), with a limit for the call.
    pub(crate) async fn state_within(
        &self,
        within: Duration,
    ) -> Result<TransportState, ControlError> {
        let info = self
            .soap
            .action_within("GetTransportInfo", "<InstanceID>0</InstanceID>", within)
            .await?;
        Ok(TransportState::parse(
            &field(&info, "CurrentTransportState").unwrap_or_default(),
        ))
    }

    /// `Play`, with a limit for the call.
    pub(crate) async fn play_within(&self, within: Duration) -> Result<(), ControlError> {
        self.soap
            .action_within("Play", "<InstanceID>0</InstanceID><Speed>1</Speed>", within)
            .await
            .map(drop)
    }

    /// `Stop`, with a limit for the call.
    pub(crate) async fn stop_within(&self, within: Duration) -> Result<(), ControlError> {
        self.soap
            .action_within("Stop", "<InstanceID>0</InstanceID>", within)
            .await
            .map(drop)
    }

    /// The actions the renderer accepts now, in lower case; `None` when it has no
    /// `GetCurrentTransportActions` (UPnP error 401, invalid action).
    pub(crate) async fn allowed_actions(
        &self,
        within: Duration,
    ) -> Result<Option<Vec<String>>, ControlError> {
        let body = "<InstanceID>0</InstanceID>";
        match self
            .soap
            .action_within("GetCurrentTransportActions", body, within)
            .await
        {
            // a renderer that lists no actions says nothing: the state has to do
            Ok(answer) => Ok(Some(
                field(&answer, "Actions")
                    .unwrap_or_default()
                    .split(',')
                    .map(|action| action.trim().to_ascii_lowercase())
                    .filter(|action| !action.is_empty())
                    .collect::<Vec<_>>(),
            )
            .filter(|actions| !actions.is_empty())),
            Err(ControlError::Fault { code: 401, .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Forgets a next address that an earlier stream left (gapless songs are queued there), so
    /// that the renderer does not jump to it when the transport starts. A renderer without
    /// `SetNextAVTransportURI` has nothing to forget: errors are ignored.
    pub(crate) async fn clear_next(&self, within: Duration) {
        let arguments =
            "<InstanceID>0</InstanceID><NextURI></NextURI><NextURIMetaData></NextURIMetaData>";
        let _ = self
            .soap
            .action_within("SetNextAVTransportURI", arguments, within)
            .await;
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

    /// The RenderingControl of a device in this process, which answers the actions itself.
    pub fn local(handler: Arc<dyn LocalControl>) -> RenderingControl {
        RenderingControl {
            soap: Soap::local(handler),
        }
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
    pub(crate) async fn set_volume(&self, volume: u8) -> Result<(), ControlError> {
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

    /// The ConnectionManager of a device in this process, which answers the actions itself.
    pub fn local(handler: Arc<dyn LocalControl>) -> ConnectionManager {
        ConnectionManager {
            soap: Soap::local(handler),
        }
    }

    /// The MIME types the renderer says it can play, in lowercase and without parameters
    /// (`audio/flac`), each once.
    pub(crate) async fn supported_types(&self) -> Result<Vec<String>, ControlError> {
        let body = self.soap.action("GetProtocolInfo", "").await?;
        let sink = field_unlimited(&body, "Sink").ok_or(ControlError::BadAnswer)?;
        Ok(parse_sink(&sink))
    }
}

#[cfg(test)]
mod tests;
