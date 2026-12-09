//! Finding media renderers (speakers and receivers) on the network, ready to be controlled.
//!
//! [`discover_renderers`] searches with SSDP, fetches the description of every renderer that
//! answered, and returns one [`Renderer`] for each device that has an `AVTransport` service.
//! Front ends use it instead of putting the pieces together themselves.

use std::time::Duration;

use crate::playlist::Station;
use crate::ssdp::discovery::discover_once;
use crate::ssdp::{DeviceKind, DiscoveryConfig, SearchTarget, SsdpError};
use crate::stream::StreamError;
use crate::upnp::{
    AvTransport, ConnectionManager, ControlError, DescriptionClient, FetchConfig, RenderingControl,
    ServiceKind,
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

impl Renderer {
    /// The MIME types the renderer says it can play (lowercase, without parameters). Empty when
    /// it would not say.
    pub(crate) async fn supported_types(&self) -> Vec<String> {
        match &self.connection {
            Some(connection) => connection.supported_types().await.unwrap_or_default(),
            None => Vec::new(),
        }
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
