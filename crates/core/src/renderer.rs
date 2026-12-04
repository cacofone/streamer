//! Finding media renderers (speakers and receivers) on the network, ready to be controlled.
//!
//! [`discover_renderers`] searches with SSDP, fetches the description of every renderer that
//! answered, and returns one [`Renderer`] for each device that has an `AVTransport` service.
//! Front ends use it instead of putting the pieces together themselves.

use std::time::Duration;

use crate::playlist::Station;
use crate::ssdp::discovery::discover_once;
use crate::ssdp::{DeviceKind, DiscoveryConfig, SearchTarget, SsdpError};
use crate::upnp::{
    AvTransport, ControlError, DescriptionClient, FetchConfig, RenderingControl, ServiceKind,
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
    /// Playback control.
    pub transport: AvTransport,
    /// Volume control; `None` if the renderer has no `RenderingControl` service.
    pub volume: Option<RenderingControl>,
}

impl Renderer {
    /// Whether `query` is this renderer's uuid, or part of its name (ignoring case).
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        !query.is_empty()
            && (self.uuid.to_lowercase() == query || self.name.to_lowercase().contains(&query))
    }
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
            let description = client.fetch(&device.location, &device.address).await.ok()?;
            let mut renderers = Vec::new();
            for node in description.nodes() {
                let Some(service) = node.service(ServiceKind::AVTransport) else {
                    continue;
                };
                let Ok(transport) = AvTransport::new(service, &device.address) else {
                    continue;
                };
                let volume = node
                    .service(ServiceKind::RenderingControl)
                    .and_then(|s| RenderingControl::new(s, &device.address).ok());
                renderers.push(Renderer {
                    name: node.friendly_name.clone(),
                    model: node.model_name.clone(),
                    uuid: node.uuid.clone(),
                    address: device.address.clone(),
                    transport,
                    volume,
                });
            }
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
        transport.set_stream(&uri, &title, logo).await?;
    }
    transport.play().await
}
