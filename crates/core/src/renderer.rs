//! Finding media renderers (speakers and receivers) on the network, ready to be controlled.
//!
//! [`discover_renderers`] searches with SSDP, fetches the description of every renderer that
//! answered, and returns one [`Renderer`] for each device that has an `AVTransport` service.
//! Front ends use it instead of putting the pieces together themselves.

use std::sync::Arc;
use std::time::Duration;

use crate::local::{Card, LocalHandler, UsbCard};
use crate::playlist::Station;
use crate::ssdp::discovery::discover_once;
use crate::ssdp::{DeviceKind, DiscoveryConfig, SearchTarget, SsdpError};
use crate::stream::StreamError;
use crate::stream::pcm::OutputFormat;
use crate::stream::wavrelay::PipeHub;
use crate::upnp::{
    AvTransport, ConnectionManager, ControlError, DescriptionClient, FetchConfig, LocalControl,
    RenderingControl, ServiceKind,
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
    /// What makes this a device of this computer (a sound card) and not a speaker on the network;
    /// `None` for every speaker.
    pub local: Option<LocalDevice>,
}

/// What is special about a device of the computer that runs the program.
#[derive(Debug, Clone)]
pub struct LocalDevice {
    /// The exact (rate, depth) modes the device opens, read from the device.
    pub modes: Arc<[OutputFormat]>,
    /// Where the relay's stream reaches the device: in memory, with no network in between.
    pub pipes: PipeHub,
}

/// A sound card of this computer as a renderer: the player talks to it like to a speaker, and
/// the calls are answered in the process (see [`crate::local`]). Its uuid is made of its USB id,
/// so it is the same device after it is plugged in again.
pub fn local_renderer(card: &UsbCard, io: Card) -> Renderer {
    let modes: Arc<[OutputFormat]> = card.modes.clone().into();
    let pipes = PipeHub::new();
    let handler: Arc<dyn LocalControl> = LocalHandler::new(io, Arc::clone(&modes), pipes.clone());
    Renderer {
        name: card.name.clone(),
        model: None,
        uuid: card.uuid(),
        // the relay of this device serves in memory: the address is only a name
        address: "127.0.0.1".to_string(),
        location: card.location(),
        transport: AvTransport::local(Arc::clone(&handler)),
        volume: Some(RenderingControl::local(Arc::clone(&handler))),
        connection: Some(ConnectionManager::local(handler)),
        local: Some(LocalDevice { modes, pipes }),
    }
}

/// The sound cards of this computer that play, as renderers: the USB cards that are plugged in
/// now. Empty on a system where they cannot be read.
pub fn local_renderers() -> Vec<Renderer> {
    #[cfg(target_os = "linux")]
    {
        crate::local::usb_cards(&crate::local::ProcAsound::new())
            .iter()
            .map(|card| local_renderer(card, crate::local::alsa_card(card)))
            .collect()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Vec::new()
    }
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

impl Renderer {
    /// The MIME types the renderer says it can play (lowercase, without parameters). Empty when
    /// it would not say.
    pub(crate) async fn supported_types(&self) -> Vec<String> {
        match &self.connection {
            Some(connection) => connection.supported_types().await.unwrap_or_default(),
            None => Vec::new(),
        }
    }

    /// Where it is, for showing: the address of a speaker, nothing for a card of this computer
    /// (its name says that).
    pub fn place(&self) -> Option<&str> {
        (!self.is_local()).then_some(self.address.as_str())
    }

    /// Whether this is a device of the computer that runs the program (a sound card), answered
    /// in the process, and not a speaker on the network.
    pub fn is_local(&self) -> bool {
        self.local.is_some()
    }

    /// The exact modes of a device of this computer; `None` for a speaker.
    pub fn modes(&self) -> Option<&[OutputFormat]> {
        self.local.as_ref().map(|local| &*local.modes)
    }

    /// Whether `query` is this renderer's uuid, or part of its name (ignoring case).
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        !query.is_empty()
            && (self.uuid.to_lowercase() == query || self.name.to_lowercase().contains(&query))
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
            local: None,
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
    if location.starts_with("local:") {
        // a card of this computer is found again by its USB id, not by an address
        return local_renderers()
            .into_iter()
            .find(|r| r.uuid == uuid)
            .ok_or(FetchRendererError::Unreachable);
    }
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
    let local = local_renderers();
    add_local(discover_speakers(timeout, interfaces).await, local)
}

/// The speakers that were found, with the cards of this computer among them, ordered by name.
fn add_local(
    speakers: Result<Vec<Renderer>, SsdpError>,
    local: Vec<Renderer>,
) -> Result<Vec<Renderer>, SsdpError> {
    match speakers {
        Ok(mut found) => {
            found.extend(local);
            found.sort_by_key(|r| r.name.to_lowercase());
            Ok(found)
        }
        // a computer with no network still has its own sound card
        Err(_) if !local.is_empty() => Ok(local),
        Err(error) => Err(error),
    }
}

/// The speakers on the network (see [`discover_renderers`], which adds the cards of this computer).
async fn discover_speakers(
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
    Ok(describe(devices).await)
}

/// The renderers that the media renderers among `devices` tell about in their descriptions.
async fn describe(devices: Vec<crate::ssdp::Device>) -> Vec<Renderer> {
    let Ok(client) = DescriptionClient::new(FetchConfig {
        total_timeout: Duration::from_secs(3),
        ..FetchConfig::default()
    }) else {
        return Vec::new();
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
    found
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssdp::Device;
    use streamer_testkit::device::FakeDevice;
    use streamer_testkit::presets::Preset;

    fn found(uuid: &str, location: &str, kind: DeviceKind) -> Device {
        Device {
            uuid: uuid.to_string(),
            location: location.to_string(),
            kind,
            server: None,
            address: "127.0.0.1".to_string(),
            expires_in_secs: 1800,
        }
    }

    #[tokio::test]
    async fn the_renderers_of_the_found_devices_are_described_once_and_by_name() {
        let kitchen = FakeDevice::start(Preset::RendererFlat.build("Kitchen"))
            .await
            .unwrap();
        let attic = FakeDevice::start(Preset::RendererFlat.build("attic"))
            .await
            .unwrap();
        let server = FakeDevice::start(Preset::MediaServer.build("Library"))
            .await
            .unwrap();
        let devices = vec![
            found("a", &kitchen.location(), DeviceKind::MediaRenderer),
            // the same description again: one box with several entries
            found("a2", &kitchen.location(), DeviceKind::MediaRenderer),
            found("b", &attic.location(), DeviceKind::MediaRenderer),
            // not a renderer: left alone
            found("c", &server.location(), DeviceKind::MediaServer),
            // a renderer whose description cannot be fetched is left out
            found(
                "d",
                "http://127.0.0.1:1/none.xml",
                DeviceKind::MediaRenderer,
            ),
        ];
        let renderers = describe(devices).await;
        let names: Vec<&str> = renderers.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["attic", "Kitchen"], "by name, ignoring case");
    }

    fn card(name: &str) -> Renderer {
        let service = crate::upnp::Service {
            service_type: "urn:schemas-upnp-org:service:AVTransport:1".to_string(),
            kind: ServiceKind::AVTransport,
            version: 1,
            service_id: String::new(),
            scpd_url: "http://192.0.2.5/scpd".to_string(),
            control_url: "http://192.0.2.5/ctl".to_string(),
            event_sub_url: None,
        };
        Renderer {
            name: name.to_string(),
            model: None,
            uuid: name.to_string(),
            address: "192.0.2.5".to_string(),
            location: String::new(),
            transport: AvTransport::new(&service, "192.0.2.5").unwrap(),
            volume: None,
            connection: None,
            local: None,
        }
    }

    fn names(renderers: &[Renderer]) -> Vec<&str> {
        renderers.iter().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn the_cards_of_this_computer_join_the_speakers_in_the_order_of_their_names() {
        let both = add_local(Ok(vec![card("Kitchen")]), vec![card("alsa card")]).unwrap();
        assert_eq!(names(&both), ["alsa card", "Kitchen"]);
    }

    #[test]
    fn without_a_network_the_cards_are_all_there_is_and_without_cards_the_error_stands() {
        let only_cards = add_local(Err(SsdpError::NoUsableInterface), vec![card("alsa card")]);
        assert_eq!(names(&only_cards.unwrap()), ["alsa card"]);
        let nothing = add_local(Err(SsdpError::NoUsableInterface), Vec::new());
        assert!(matches!(nothing, Err(SsdpError::NoUsableInterface)));
    }
}
