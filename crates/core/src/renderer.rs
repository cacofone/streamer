//! Finding media renderers (speakers and receivers) on the network, ready to be controlled.
//!
//! [`discover_renderers`] searches with SSDP, fetches the description of every renderer that
//! answered, and returns one [`Renderer`] for each device that has an `AVTransport` service.
//! Front ends use it instead of putting the pieces together themselves.

use std::time::{Duration, Instant};

use crate::playlist::Station;
use crate::ssdp::discovery::discover_once;
use crate::ssdp::{DeviceKind, DiscoveryConfig, SearchTarget, SsdpError};
use crate::stream::plan::{self, Plan};
use crate::stream::probe::{Container, ProbeOptions, probe};
use crate::stream::{BufferConfig, BufferStatus, Relay, RelayControl, StreamClient, StreamError};
use crate::upnp::{
    AvTransport, ConnectionManager, ControlError, DescriptionClient, FetchConfig, PlayTiming,
    RenderingControl, ServiceKind, StreamMeta,
};

/// A renderer that can be controlled.
#[derive(Debug, Clone)]
pub struct Renderer {
    /// The friendly name from the description.
    pub name: String,
    /// The model name, if the description has one.
    pub model: Option<String>,
    /// The device's uuid, without the `uuid:` prefix.
    pub uuid: String,
    /// The IPv4 address.
    pub address: String,
    /// The address of the device description, from which the renderer can be found again later
    /// without searching for it (see [`fetch_renderer`]).
    pub location: String,
    /// Playback control.
    pub transport: AvTransport,
    /// Volume control; `None` if the renderer has no `RenderingControl` service.
    pub volume: Option<RenderingControl>,
    /// What the renderer can play; `None` if it has no `ConnectionManager` service.
    pub connection: Option<ConnectionManager>,
}

/// Why a station could not be played.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlayError {
    /// The renderer refused or did not start.
    #[error(transparent)]
    Control(#[from] ControlError),
    /// The stream could not be relayed.
    #[error(transparent)]
    Stream(#[from] StreamError),
    /// The renderer cannot play the stream and it cannot be converted.
    #[error("{0}")]
    Unsupported(String),
}

/// How [`Renderer::play_station_with`] plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayOptions {
    /// How a converted stream is buffered; `None` passes it on as it arrives. The default is 5
    /// seconds before the start and 20 at most.
    pub buffer: Option<BufferConfig>,
    /// Whether the renderer is told each new song of a converted stream, by ending the stream
    /// at the change and giving it the address of the next (see
    /// [`RelayControl::prepare_handoff`]). Without it, it shows the song it was started with.
    pub song_handoff: bool,
    /// Fill the buffer of a converted stream before the renderer is told about it, for at most
    /// this long, so that what the renderer plays goes on meanwhile and the switch is quick. A
    /// station that does not fill in time (or cannot be reached) is an error, and the renderer
    /// has not been touched. `None` tells the renderer at once.
    pub preroll: Option<Duration>,
}

impl Default for PlayOptions {
    fn default() -> PlayOptions {
        PlayOptions {
            buffer: Some(BufferConfig::default()),
            song_handoff: true,
            preroll: None,
        }
    }
}

impl PlayOptions {
    /// Options with a buffer that waits for `seconds` of audio (and holds four times as much);
    /// `0` means no buffer.
    pub fn with_buffer_seconds(seconds: u64) -> PlayOptions {
        PlayOptions {
            buffer: (seconds > 0).then(|| BufferConfig::from_prefill_seconds(seconds)),
            ..PlayOptions::default()
        }
    }

    /// The same options, with the buffer filled for at most `limit` before the renderer is told
    /// (see [`PlayOptions::preroll`]).
    pub fn with_preroll(mut self, limit: Option<Duration>) -> PlayOptions {
        self.preroll = limit;
        self
    }

    /// The same options, with the song hand-off switched on or off.
    pub fn with_song_handoff(mut self, on: bool) -> PlayOptions {
        self.song_handoff = on;
        self
    }
}

/// A station that is playing. If the stream goes through a relay on this machine, the relay
/// runs as long as this value lives: keep it while the station plays.
#[derive(Debug)]
pub struct Playback {
    relay: Option<Relay>,
    note: Option<String>,
    /// When the renderer has played out what it was sent before this station: the moment the old
    /// stream was ended plus what it had ahead. None unless it went over from another station
    /// by itself.
    audible_at: Option<Instant>,
}

impl Playback {
    /// A stream that goes straight to the renderer, with no relay.
    pub fn direct() -> Playback {
        Playback {
            relay: None,
            note: None,
            audible_at: None,
        }
    }

    /// How long until this station is heard: the renderer goes over from the station that played
    /// by itself, after it has played the audio it was sent. Zero when it plays at once.
    pub fn audible_after(&self) -> Duration {
        self.audible_at.map_or(Duration::ZERO, |at| {
            at.saturating_duration_since(Instant::now())
        })
    }

    /// The same playback, heard from this moment on.
    pub fn heard_from(mut self, at: Instant) -> Playback {
        self.audible_at = Some(at);
        self
    }

    /// The moment this station is heard, counted from when the old stream was ended: None when
    /// it plays at once.
    pub fn audible_at(&self) -> Option<Instant> {
        self.audible_at
    }

    /// Whether the renderer gets the stream from this program, converted.
    pub fn is_relayed(&self) -> bool {
        self.relay.is_some()
    }

    /// How full the buffer is, when the stream goes through a relay with a buffer.
    pub fn buffer(&self) -> Option<BufferStatus> {
        self.relay.as_ref().and_then(Relay::buffer)
    }

    /// How many times the renderer has connected to the relay for this stream.
    pub fn connections(&self) -> u64 {
        self.relay.as_ref().map_or(0, Relay::connections)
    }

    /// The control to pause and resume the processing of a relayed stream; `None` when the stream
    /// is not relayed, or not buffered.
    pub fn control(&self) -> Option<RelayControl> {
        self.relay.as_ref().and_then(Relay::control)
    }

    /// The address this computer serves the stream at, when it is relayed: that is the address
    /// the renderer reports as what it is playing.
    pub fn relay_url(&self) -> Option<&str> {
        self.relay.as_ref().map(Relay::url)
    }

    /// A line that says how the stream is played when it is not simply sent to the renderer.
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }
}

impl Renderer {
    /// The MIME types the renderer says it can play (lowercase, without parameters). Empty when
    /// it would not say.
    pub async fn supported_types(&self) -> Vec<String> {
        match &self.connection {
            Some(connection) => connection.supported_types().await.unwrap_or_default(),
            None => Vec::new(),
        }
    }

    /// Plays a station on this renderer.
    ///
    /// The stream is looked at first (unless the station already says what it is). If the
    /// renderer can play it, it gets the station's own address. If it cannot (an Ogg FLAC stream
    /// on a renderer that only knows plain FLAC), this program serves a converted copy and gives
    /// the renderer that address: see [`Playback`]. If the renderer will not start a stream it
    /// says it supports, the stream is served by this program as it is, and tried once more.
    pub async fn play_station(&self, station: &Station) -> Result<Playback, PlayError> {
        self.play_station_with(station, &PlayOptions::default())
            .await
    }

    /// Like [`play_station`](Self::play_station), with the options chosen.
    pub async fn play_station_with(
        &self,
        station: &Station,
        options: &PlayOptions,
    ) -> Result<Playback, PlayError> {
        self.play_station_observed(station, options, &|_| {}).await
    }

    /// Like [`play_station_with`](Self::play_station_with), and `on_relay` is called with the
    /// control of the relay the moment the relay exists, while the stream is still starting, so
    /// that the caller can show its buffer fill. It is not called when the stream goes straight
    /// to the renderer: then there is no buffer.
    pub async fn play_station_observed(
        &self,
        station: &Station,
        options: &PlayOptions,
        on_relay: &(dyn Fn(RelayControl) + Sync),
    ) -> Result<Playback, PlayError> {
        self.start_station(station, options, None, on_relay).await
    }

    /// Like [`play_station_observed`](Self::play_station_observed), for a renderer that plays a
    /// relayed station now (`playing` is the control of its relay). The new station's buffer is
    /// filled first (see [`PlayOptions::preroll`]); then the renderer is given it as the next
    /// stream, and the stream that plays is ended at its next frame, so that the renderer goes
    /// from one to the other by itself and shows the new station's name. A renderer that does
    /// not take it that way is given the new address at once, as with `play_station_observed`.
    pub async fn switch_station_observed(
        &self,
        station: &Station,
        options: &PlayOptions,
        playing: &RelayControl,
        on_relay: &(dyn Fn(RelayControl) + Sync),
    ) -> Result<Playback, PlayError> {
        self.start_station(station, options, Some(playing), on_relay)
            .await
    }

    async fn start_station(
        &self,
        station: &Station,
        options: &PlayOptions,
        playing: Option<&RelayControl>,
        on_relay: &(dyn Fn(RelayControl) + Sync),
    ) -> Result<Playback, PlayError> {
        let container = match Container::from_label(station.container.as_deref().unwrap_or("")) {
            Container::Unknown => self.look_at(&station.url).await,
            known => known,
        };
        let sink = self.supported_types().await;
        let logo = station.logo.as_deref();
        match plan::decide(container, &sink) {
            Plan::Direct => {
                let direct = self
                    .transport
                    .play_stream(&station.url, &station.name, logo)
                    .await;
                match direct {
                    Ok(()) => Ok(Playback::direct()),
                    // the renderer says it can play this, but does not: serve it ourselves
                    Err(ControlError::DidNotStart) if container != Container::Unknown => {
                        let mime = container.mime_types()[0];
                        tracing::debug!(%mime, "the renderer did not start the stream: relaying it");
                        let playback = self
                            .play_through_relay(
                                station,
                                crate::stream::Conversion::Passthrough,
                                mime,
                                options,
                                playing,
                                on_relay,
                            )
                            .await?;
                        Ok(playback)
                    }
                    Err(error) => Err(error.into()),
                }
            }
            Plan::Relay { conversion, mime } => {
                self.play_through_relay(station, conversion, mime, options, playing, on_relay)
                    .await
            }
            Plan::Unsupported(why) => Err(PlayError::Unsupported(why)),
        }
    }

    async fn look_at(&self, url: &str) -> Container {
        let Ok(client) = StreamClient::new() else {
            return Container::Unknown;
        };
        let options = ProbeOptions {
            measure: None,
            timeout: std::time::Duration::from_secs(8),
        };
        match probe(&client, url, &options).await {
            Ok(info) => info.container,
            Err(error) => {
                tracing::debug!(%error, "could not look at the stream");
                Container::Unknown
            }
        }
    }

    async fn play_through_relay(
        &self,
        station: &Station,
        conversion: crate::stream::Conversion,
        mime: &'static str,
        options: &PlayOptions,
        playing: Option<&RelayControl>,
        on_relay: &(dyn Fn(RelayControl) + Sync),
    ) -> Result<Playback, PlayError> {
        // the steps of a switch from a station that plays are logged with the time since here
        let began = std::time::Instant::now();
        let say = |step: &str| {
            if playing.is_some() {
                tracing::debug!(at = ?began.elapsed(), station = %station.name, "switch: {step}");
            }
        };
        say("the new station is being loaded");
        let address = self
            .address
            .parse()
            .map_err(|_| StreamError::Io("the renderer has no usable address".into()))?;
        let mut relay =
            Relay::start_with(&station.url, conversion, mime, address, options.buffer).await?;
        // from here on there is a buffer, and it is filling
        if let Some(control) = relay.control() {
            on_relay(control);
        }
        say("its buffer starts to fill");
        // what plays now goes on while the buffer fills: the renderer is told when it is ready
        if let (Some(limit), Some(control)) = (options.preroll, relay.control()) {
            control.wait_until_ready(limit).await?;
            say("its buffer is full");
        }
        // the relay holds back the first seconds of audio: the renderer may wait that long
        let mut timing = PlayTiming::default();
        if let Some(buffer) = options.buffer
            && conversion == crate::stream::Conversion::OggFlacToFlac
        {
            timing.start_timeout += buffer.prefill;
            timing.load_timeout += buffer.prefill;
        }
        // The station says what the song is soon after it is connected to, while the renderer is
        // loading anyway (it waits for the buffer): the renderer is told the song along with
        // the station, so that it can show both. A stream that says nothing costs a short wait.
        let track = match relay.control() {
            Some(control) => control.wait_for_track(Duration::from_millis(1500)).await,
            None => None,
        };
        say("the song of the new station is known");
        let meta = StreamMeta {
            station: &station.name,
            logo: station.logo.as_deref(),
            mime: Some(mime),
            track: track.as_ref(),
        };
        let audible_at = match (playing, relay.control()) {
            (Some(playing), Some(control)) => {
                self.take_over_from(playing, &control, relay.url(), &meta, &say)
                    .await
            }
            _ => None,
        };
        if audible_at.is_some() {
            say("done: the renderer goes over by itself");
        } else {
            self.transport
                .play_stream_meta(relay.url(), &meta, timing)
                .await?;
            say("done: the renderer was given the new address");
        }
        if options.song_handoff
            && conversion == crate::stream::Conversion::OggFlacToFlac
            && let Some(control) = relay.control()
        {
            relay.attach(tokio::spawn(hand_over_songs(
                self.transport.clone(),
                control,
                station.clone(),
                mime,
                track,
            )));
        }
        let note = match conversion {
            crate::stream::Conversion::OggFlacToFlac => {
                "Ogg FLAC is converted to plain FLAC here, because the renderer cannot play Ogg"
            }
            crate::stream::Conversion::Passthrough => {
                "the stream is relayed through this computer, because the renderer would not play it directly"
            }
        };
        Ok(Playback {
            relay: Some(relay),
            note: Some(note.to_string()),
            audible_at,
        })
    }

    /// Gives the renderer the new relay as the next stream and ends the stream that plays, so
    /// that the renderer goes on with the new one by itself. Says whether the renderer is
    /// being sent the new stream, and then when it has played out what it was sent before; when not,
    /// the renderer is given the new address by the caller.
    async fn take_over_from(
        &self,
        playing: &RelayControl,
        next: &RelayControl,
        url: &str,
        meta: &StreamMeta<'_>,
        say: &(dyn Fn(&str) + Sync),
    ) -> Option<Instant> {
        // the renderer asks for the next stream at once: it is held at the gate until the
        // stream that plays has ended
        next.close_gate();
        if let Err(error) = self.transport.set_next_stream_meta(url, meta).await {
            tracing::debug!(%error, "the renderer would not take the next station");
            next.open_gate();
            return None;
        }
        say("the renderer was told the next station");
        // the old stream ends between two frames; the renderer plays what it has been sent
        // first, which is what the old relay had ahead of it
        let old_ahead = playing.status().ahead;
        // the old audio is played out this long after the stream ended, not after the waits below
        let audible_at = Instant::now() + old_ahead;
        playing.end_stream();
        if !playing.wait_until_idle(Duration::from_secs(3)).await {
            tracing::debug!("the stream that played did not end");
        }
        tracing::debug!(
            ?old_ahead,
            "switch: the old stream ended; the renderer plays what it holds first"
        );
        say("the old stream ended");
        next.open_gate();
        let sending = next.wait_until_sending(Duration::from_secs(12)).await;
        say(if sending {
            "the new stream is being sent to the renderer"
        } else {
            "the renderer did not take the new stream"
        });
        sending.then_some(audible_at)
    }

    /// Whether `query` is this renderer's uuid, or part of its name (ignoring case).
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        !query.is_empty()
            && (self.uuid.to_lowercase() == query || self.name.to_lowercase().contains(&query))
    }
}

/// Tells the renderer each new song of a relayed stream, for as long as the relay lives.
///
/// A renderer shows what it was told when the stream started, and takes no song titles from
/// inside the stream. So when the station announces a song, the renderer is told it as the track
/// to play next, and the relay ends the stream where the song starts (see
/// [`RelayControl::prepare_handoff`]). If the renderer refuses, the relay keeps streaming and
/// only the title is old.
async fn hand_over_songs(
    transport: AvTransport,
    control: RelayControl,
    station: Station,
    mime: &'static str,
    mut shown: Option<crate::stream::TrackInfo>,
) {
    loop {
        tokio::time::sleep(Duration::from_millis(250)).await;
        // paused, or given up for another station: the renderer is told nothing
        if control.is_paused() || control.is_retired() {
            continue;
        }
        let Some(latest) = control.latest_track().filter(|t| !t.is_empty()) else {
            continue;
        };
        if shown.as_ref() == Some(&latest) {
            continue;
        }
        shown = Some(latest.clone());
        let url = control.prepare_handoff(&latest);
        let meta = StreamMeta {
            station: &station.name,
            logo: station.logo.as_deref(),
            mime: Some(mime),
            track: Some(&latest),
        };
        match transport.set_next_stream_meta(&url, &meta).await {
            Ok(()) => {
                tracing::debug!(song = ?latest.headline(), %url, "the renderer was told the next song")
            }
            Err(error) => {
                tracing::debug!(%error, "the renderer would not take the next song");
                control.cancel_handoff();
            }
        }
    }
}

/// The renderers that the description at `location` tells about (a box may hold several).
/// Empty when the description cannot be fetched.
async fn renderers_of(client: &DescriptionClient, location: &str, address: &str) -> Vec<Renderer> {
    let Ok(description) = client.fetch(location, address).await else {
        return Vec::new();
    };
    let mut renderers = Vec::new();
    for node in description.nodes() {
        let Some(service) = node.service(ServiceKind::AVTransport) else {
            continue;
        };
        let Ok(transport) = AvTransport::new(service, address) else {
            continue;
        };
        let volume = node
            .service(ServiceKind::RenderingControl)
            .and_then(|s| RenderingControl::new(s, address).ok());
        let connection = node
            .service(ServiceKind::ConnectionManager)
            .and_then(|s| ConnectionManager::new(s, address).ok());
        renderers.push(Renderer {
            connection,
            name: node.friendly_name.clone(),
            model: node.model_name.clone(),
            uuid: node.uuid.clone(),
            address: address.to_string(),
            location: location.to_string(),
            transport,
            volume,
        });
    }
    renderers
}

/// Why a renderer could not be fetched from its description address.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FetchRendererError {
    /// The address is not a usable description address.
    #[error("not a usable address: {0}")]
    BadAddress(String),
    /// Nothing answered, or what answered was not a description.
    #[error("the renderer did not answer")]
    Unreachable,
    /// The device answered, but it has no renderer with this uuid: another device has this
    /// address now.
    #[error("another device is at this address now")]
    Other,
}

/// Finds the renderer with `uuid` by asking the device description at `location`, without
/// searching the network: it takes a moment where a search takes seconds. This is how a renderer
/// that was used before is found again; when it fails (the device has another address now, or
/// is off), search for it with [`discover_renderers`].
pub async fn fetch_renderer(
    location: &str,
    uuid: &str,
    timeout: Duration,
) -> Result<Renderer, FetchRendererError> {
    let url =
        url::Url::parse(location).map_err(|e| FetchRendererError::BadAddress(e.to_string()))?;
    let address = match url.host() {
        Some(url::Host::Ipv4(address)) => address.to_string(),
        _ => return Err(FetchRendererError::BadAddress(location.to_string())),
    };
    let client = DescriptionClient::new(FetchConfig {
        total_timeout: timeout,
        connect_timeout: timeout.min(Duration::from_secs(2)),
        ..FetchConfig::default()
    })
    .map_err(|_| FetchRendererError::Unreachable)?;
    let renderers = renderers_of(&client, location, &address).await;
    if renderers.is_empty() {
        return Err(FetchRendererError::Unreachable);
    }
    renderers
        .into_iter()
        .find(|r| r.uuid == uuid)
        .ok_or(FetchRendererError::Other)
}

/// Searches for renderers for `timeout` and returns them ordered by name.
///
/// `interfaces` limits the search to these network interfaces (name or IPv4 address); `None`
/// uses the default selection. A renderer whose description cannot be fetched is left out.
pub async fn discover_renderers(
    timeout: Duration,
    interfaces: Option<Vec<String>>,
) -> Result<Vec<Renderer>, SsdpError> {
    let config = DiscoveryConfig {
        targets: vec![SearchTarget::MediaRenderer],
        mx_secs: u8::try_from(timeout.as_secs().clamp(1, 3)).unwrap_or(3),
        search_interval_secs: 0,
        interfaces,
        ..DiscoveryConfig::default()
    };
    let devices = discover_once(config, timeout).await?;
    let Ok(client) = DescriptionClient::new(FetchConfig {
        total_timeout: Duration::from_secs(3),
        ..FetchConfig::default()
    }) else {
        return Ok(Vec::new());
    };

    let mut tasks = tokio::task::JoinSet::new();
    let mut seen: Vec<(String, String)> = Vec::new();
    for device in devices
        .into_iter()
        .filter(|d| d.kind == DeviceKind::MediaRenderer)
    {
        // one description can serve several entries of the same box
        let key = (device.location.clone(), device.address.clone());
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let client = client.clone();
        tasks.spawn(async move {
            let renderers = renderers_of(&client, &device.location, &device.address).await;
            Some(renderers)
        });
    }

    let mut found: Vec<Renderer> = Vec::new();
    while let Some(done) = tasks.join_next().await {
        if let Ok(Some(renderers)) = done {
            for renderer in renderers {
                if !found.iter().any(|r| r.uuid == renderer.uuid) {
                    found.push(renderer);
                }
            }
        }
    }
    found.sort_by_key(|r| r.name.to_lowercase());
    Ok(found)
}

/// Resumes playback of what is loaded on the renderer.
///
/// A live stream cannot be resumed after a pause: its connection has gone stale and playing on
/// stutters and stops. So a stream without a length is loaded again first, with the name and logo
/// from `stations` when the stream is one of them. A track with a length resumes in place.
pub async fn resume(transport: &AvTransport, stations: &[Station]) -> Result<(), ControlError> {
    let status = transport.status().await.ok();
    if let Some(status) = status
        && status.duration.is_none()
        && let Some(uri) = status.uri
    {
        let known = stations.iter().find(|s| s.url == uri);
        let title = known
            .map(|s| s.name.clone())
            .or(status.title)
            .unwrap_or_else(|| uri.clone());
        let logo = known.and_then(|s| s.logo.as_deref());
        return transport.play_stream(&uri, &title, logo).await;
    }
    transport.play().await
}

/// Resumes a live stream that goes through a relay of this program, after it was paused with
/// [`RelayControl::pause`] and `AVTransport` `Pause`.
///
/// A live stream cannot go on from where it was paused, so this starts it again. The relay
/// throws away what it had buffered and connects to the station; when its buffer holds the
/// first seconds again (this takes the start delay, and the caller can show the buffer filling),
/// the renderer is stopped and told to load the relay's address, a fresh one that it has not
/// loaded before, and play it. Without `station` (it is not known which one it is) the renderer
/// reloads what it has, as [`resume`] does.
pub async fn resume_relayed(
    transport: &AvTransport,
    stations: &[Station],
    control: &RelayControl,
    station: Option<&Station>,
) -> Result<(), ControlError> {
    control.resume().await;
    // the renderer is told when there is something to play, so that it does not wait for it
    let filled = control.wait_until_buffered().await;
    tracing::debug!(filled, "resume: the relay started again");
    let Some(station) = station else {
        return resume(transport, stations).await;
    };
    // A renderer that is paused and is told to load the address it already has may take it for
    // the stream it has, and play on from its old connection, which is closed: so it is stopped
    // first, and the address is a new one.
    let _ = transport.stop().await;
    let url = control.fresh_url();
    tracing::debug!(%url, "resume: loading the stream again");
    // the song at the live edge is what plays when the stream starts
    let track = control.latest_track();
    let meta = StreamMeta {
        station: &station.name,
        logo: station.logo.as_deref(),
        mime: Some("audio/flac"),
        track: track.as_ref(),
    };
    let result = transport
        .play_stream_meta(&url, &meta, PlayTiming::default())
        .await;
    tracing::debug!(ok = result.is_ok(), "resume: the renderer was told to play");
    result
}
