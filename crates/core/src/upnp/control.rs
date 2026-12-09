//! Playback control of a media renderer through its `AVTransport` service (SOAP over HTTP).
//!
//! [`AvTransport`] sends the three actions needed to play an internet radio stream:
//! `SetAVTransportURI`, `Play` and `Stop`. The control URL comes from a device description, is
//! checked like a description location, and every value put into the XML is escaped.

use std::time::Duration;

use tokio::time::{Instant, sleep};

use url::Url;

use super::error::DescriptionError;

use super::http::{HttpClient, RequestOptions};

use super::state::TransportState;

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
    pub(crate) async fn set_stream_meta(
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
    pub(crate) async fn play_stream_typed(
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
    pub(crate) async fn play_stream_meta(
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
    pub(crate) async fn play_until_playing(&self, timing: PlayTiming) -> Result<(), ControlError> {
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
    /// cannot play (a television, say) stays in `TRANSITIONING`, and refuses the next `Play` as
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
