//! The `stations`, `play` and `stop` commands.

use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use clap::Args;
use streamer_core::playlist::{self, MAX_PLAYLIST_BYTES, Station};
use streamer_core::ssdp::discovery::discover_once;
use streamer_core::ssdp::{DeviceKind, DiscoveryConfig, SearchTarget};
use streamer_core::upnp::{AvTransport, DescriptionClient, FetchConfig, ServiceKind};

use crate::discover::CliError;

/// Where the stations are read from when `--playlist` is not given.
pub const DEFAULT_PLAYLIST: &str = "stations/wiim-custom-stations-flac.m3u";

#[derive(Debug, Clone, Args)]
pub struct PlaylistArgs {
    /// M3U playlist with the radio stations
    #[arg(long, value_name = "FILE", default_value = DEFAULT_PLAYLIST)]
    pub playlist: PathBuf,
}

#[derive(Debug, Clone, Args)]
pub struct DeviceArgs {
    /// The renderer to use: its name (or part of it) or its UUID
    #[arg(long, short, value_name = "NAME_OR_UUID")]
    pub device: String,

    /// How long to search for the renderer, in seconds
    #[arg(long, default_value_t = 4, value_parser = clap::value_parser!(u64).range(1..=60))]
    pub timeout: u64,
}

#[derive(Debug, Clone, Args)]
pub struct PlayArgs {
    /// The station: its number in `streamer stations`, or its name (or part of it).
    /// Without it, the stream already loaded on the renderer is resumed.
    pub station: Option<String>,
    #[command(flatten)]
    pub playlist: PlaylistArgs,
    #[command(flatten)]
    pub device: DeviceArgs,
}

#[derive(Debug, Clone, Args)]
pub struct StopArgs {
    #[command(flatten)]
    pub device: DeviceArgs,
}

#[derive(Debug, Clone, Args)]
pub struct StatusArgs {
    #[command(flatten)]
    pub device: DeviceArgs,

    /// M3U playlist used to name the station being played
    #[command(flatten)]
    pub playlist: PlaylistArgs,

    /// Print one JSON object instead of text
    #[arg(long)]
    pub json: bool,
}

fn fail(message: impl Into<String>) -> CliError {
    CliError::Message(message.into())
}

fn load(args: &PlaylistArgs) -> Result<Vec<Station>, CliError> {
    let path = &args.playlist;
    let size = std::fs::metadata(path)
        .map_err(|e| fail(format!("cannot read {}: {e}", path.display())))?
        .len();
    if size > MAX_PLAYLIST_BYTES as u64 {
        return Err(fail(format!("{} is too large", path.display())));
    }
    let text = std::fs::read_to_string(path)
        .map_err(|e| fail(format!("cannot read {}: {e}", path.display())))?;
    playlist::parse_m3u(&text).map_err(|e| fail(format!("{}: {e}", path.display())))
}

/// Lists the stations of the playlist.
pub fn stations<O: Write>(args: &PlaylistArgs, out: &mut O) -> Result<(), CliError> {
    let stations = load(args)?;
    let width = stations.len().to_string().len();
    for (i, station) in stations.iter().enumerate() {
        let quality = station.description.as_deref().unwrap_or("");
        writeln!(out, "{:>width$}  {}  {quality}", i + 1, station.name)?;
    }
    Ok(())
}

/// Sends a station to a renderer and starts it, or resumes what is already loaded.
pub async fn play<O: Write>(args: &PlayArgs, out: &mut O) -> Result<(), CliError> {
    // look the station up first, so a wrong name fails before the network search
    let station = match &args.station {
        Some(query) => {
            let stations = load(&args.playlist)?;
            let found = playlist::find_station(&stations, query).ok_or_else(|| {
                fail(format!(
                    "no single station matches \"{query}\" (see `streamer stations`)"
                ))
            })?;
            Some(found.clone())
        }
        None => None,
    };
    let transport = find_transport(&args.device, out).await?;
    if let Some(station) = &station {
        transport
            .set_stream(&station.url, &station.name, station.logo.as_deref())
            .await
            .map_err(|e| fail(format!("cannot set the stream: {e}")))?;
    }
    transport
        .play()
        .await
        .map_err(|e| fail(format!("cannot start playback: {e}")))?;
    match station {
        Some(station) => writeln!(out, "Playing {}", station.name)?,
        None => writeln!(out, "Playing")?,
    }
    Ok(())
}

/// Stops playback on a renderer.
pub async fn stop<O: Write>(args: &StopArgs, out: &mut O) -> Result<(), CliError> {
    let transport = find_transport(&args.device, out).await?;
    transport
        .stop()
        .await
        .map_err(|e| fail(format!("cannot stop playback: {e}")))?;
    writeln!(out, "Stopped")?;
    Ok(())
}

/// Shows what a renderer is playing.
pub async fn status<O: Write, E: Write>(
    args: &StatusArgs,
    out: &mut O,
    err: &mut E,
) -> Result<(), CliError> {
    // with --json stdout carries only the JSON object
    let transport = if args.json {
        find_transport(&args.device, &mut std::io::sink()).await?
    } else {
        find_transport(&args.device, err).await?
    };
    let status = transport
        .status()
        .await
        .map_err(|e| fail(format!("cannot read the status: {e}")))?;
    // the playlist is optional here: without it the title or the URL is shown
    let station = load(&args.playlist).ok().and_then(|stations| {
        let uri = status.uri.as_deref()?;
        stations.into_iter().find(|s| s.url == uri)
    });
    if args.json {
        let value = serde_json::json!({
            "state": status.state,
            "uri": status.uri,
            "title": status.title,
            "station": station.as_ref().map(|s| &s.name),
        });
        writeln!(out, "{value}")?;
    } else {
        writeln!(out, "State:   {}", status.state)?;
        if let Some(name) = station.as_ref().map(|s| &s.name).or(status.title.as_ref()) {
            writeln!(out, "Playing: {name}")?;
        }
        if let Some(uri) = &status.uri {
            writeln!(out, "Stream:  {uri}")?;
        }
    }
    Ok(())
}

async fn find_transport<O: Write>(args: &DeviceArgs, out: &mut O) -> Result<AvTransport, CliError> {
    let config = DiscoveryConfig {
        targets: vec![SearchTarget::MediaRenderer],
        mx_secs: u8::try_from(args.timeout.clamp(1, 3)).unwrap_or(3),
        search_interval_secs: 0,
        ..DiscoveryConfig::default()
    };
    let devices = discover_once(config, Duration::from_secs(args.timeout)).await?;
    let client = DescriptionClient::new(FetchConfig::default())
        .map_err(|e| fail(format!("cannot start: {e}")))?;
    let wanted = args.device.trim().to_lowercase();
    let mut names = Vec::new();
    for device in devices
        .iter()
        .filter(|d| d.kind == DeviceKind::MediaRenderer)
    {
        let Ok(description) = client.fetch(&device.location, &device.address).await else {
            continue;
        };
        for node in description.nodes() {
            let Some(service) = node.service(ServiceKind::AVTransport) else {
                continue;
            };
            names.push(node.friendly_name.clone());
            if node.uuid.to_lowercase() == wanted
                || node.friendly_name.to_lowercase().contains(&wanted)
            {
                writeln!(out, "Using {} ({})", node.friendly_name, device.address)?;
                return AvTransport::new(service, &device.address)
                    .map_err(|e| fail(format!("cannot control {}: {e}", node.friendly_name)));
            }
        }
    }
    if names.is_empty() {
        Err(fail("no renderers found on the network"))
    } else {
        Err(fail(format!(
            "no renderer matches \"{}\"; found: {}",
            args.device,
            names.join(", ")
        )))
    }
}
