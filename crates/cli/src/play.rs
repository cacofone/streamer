//! The `stations`, `play`, `stop` and `status` commands, and the search for a renderer that all
//! commands share.

use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use clap::Args;
use streamer_core::playlist::{self, MAX_PLAYLIST_BYTES, Station};
use streamer_core::renderer::{Renderer, discover_renderers};
use streamer_core::session::PcmOptions;

use crate::discover::CliError;

/// Where the stations are read from when `--playlist` is not given.
pub const DEFAULT_PLAYLIST: &str = "stations/cacofone-hifi-radio.m3u";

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

    /// Every station is decoded here: wait for this many seconds of audio before starting,
    /// and keep up to four times as much
    #[arg(long, default_value_t = 5, value_name = "SECONDS", value_parser = clap::value_parser!(u64).range(0..=60))]
    pub buffer: u64,

    /// Do not hand a station straight to the renderer when it can play it as it is: it is then
    /// decoded here and sent as WAV, like every other station
    #[arg(long)]
    pub no_direct: bool,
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

pub fn fail(message: impl Into<String>) -> CliError {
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
        let container = match (&station.status, &station.container) {
            (Some(status), _) if status != "ok" => status.as_str(),
            (_, Some(container)) => container.as_str(),
            _ => "",
        };
        writeln!(
            out,
            "{:>width$}  {}  [{container}]  {quality}",
            i + 1,
            station.name
        )?;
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
    let renderer = find_renderer(&args.device, out).await?;
    match &station {
        Some(station) => {
            let options = PcmOptions {
                prefill: Duration::from_secs(args.buffer),
                ..PcmOptions::default()
            };
            // a station that the renderer plays as it is, is given to it
            if !args.no_direct && renderer.plays_directly(station).await {
                match renderer.play_direct(station).await {
                    Ok(()) => {
                        writeln!(out, "Playing {}", station.name)?;
                        writeln!(out, "Note: the renderer fetches the stream itself.")?;
                        return Ok(());
                    }
                    Err(error) => {
                        writeln!(
                            out,
                            "The renderer would not play it itself ({error}): relaying it"
                        )?;
                    }
                }
            }
            let session = renderer
                .start_pcm(station, &options, &|_| {})
                .await
                .map_err(|e| fail(format!("cannot start playback: {e}")))?;
            writeln!(out, "Playing {}", station.name)?;
            writeln!(
                out,
                "Note: it is decoded here and sent as {}.",
                session.format().label()
            )?;
            // the renderer gets the stream from this program, so it has to stay
            writeln!(
                out,
                "Keep this running while it plays. Press Ctrl-C to stop."
            )?;
            out.flush()?;
            keep_relaying(&renderer).await;
            let _ = renderer.transport.stop().await;
            drop(session);
            writeln!(out, "Stopped")?;
        }
        None => {
            // resume what is loaded; a live stream is loaded again (see `resume`)
            let known = load(&args.playlist).unwrap_or_default();
            streamer_core::renderer::resume(&renderer.transport, &known)
                .await
                .map_err(|e| fail(format!("cannot start playback: {e}")))?;
            writeln!(out, "Playing")?;
        }
    }
    Ok(())
}

/// Waits while a relayed station plays: until Ctrl-C, or until the renderer has been stopped
/// from somewhere else.
async fn keep_relaying(renderer: &Renderer) {
    let interrupted = async {
        // if the signal handler cannot be installed, just never stop early
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    let watch = async {
        let mut stopped = 0;
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            match renderer.transport.state().await.as_deref() {
                Ok("STOPPED" | "NO_MEDIA_PRESENT") => stopped += 1,
                _ => stopped = 0,
            }
            if stopped >= 2 {
                return;
            }
        }
    };
    tokio::select! {
        () = interrupted => {}
        () = watch => {}
    }
}

/// Stops playback on a renderer.
pub async fn stop<O: Write>(args: &StopArgs, out: &mut O) -> Result<(), CliError> {
    let transport = find_renderer(&args.device, out).await?.transport;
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
    let renderer = if args.json {
        find_renderer(&args.device, &mut std::io::sink()).await?
    } else {
        find_renderer(&args.device, err).await?
    };
    let status = renderer
        .transport
        .status()
        .await
        .map_err(|e| fail(format!("cannot read the status: {e}")))?;
    // the playlist is optional here: without it the title or the URL is shown
    let station = load(&args.playlist).ok().and_then(|stations| {
        let uri = status.uri.as_deref()?;
        stations.into_iter().find(|s| s.url == uri)
    });
    // volume is optional: some renderers have no RenderingControl or refuse it
    let (volume, muted) = match &renderer.volume {
        Some(control) => (control.volume().await.ok(), control.muted().await.ok()),
        None => (None, None),
    };
    if args.json {
        let value = serde_json::json!({
            "volume": volume,
            "muted": muted,
            "position": status.position,
            "duration": status.duration,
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
        if let Some(position) = &status.position {
            match &status.duration {
                Some(duration) => writeln!(out, "Time:    {position} / {duration}")?,
                None => writeln!(out, "Time:    {position}")?,
            }
        }
        if let Some(volume) = volume {
            let mute = if muted == Some(true) { " (muted)" } else { "" };
            writeln!(out, "Volume:  {volume}{mute}")?;
        }
    }
    Ok(())
}

/// Finds the renderer the user named: by uuid, or by part of its name.
pub async fn find_renderer<O: Write>(args: &DeviceArgs, out: &mut O) -> Result<Renderer, CliError> {
    let renderers = discover_renderers(Duration::from_secs(args.timeout), None).await?;
    if let Some(found) = renderers.iter().find(|r| r.matches(&args.device)) {
        writeln!(out, "Using {} ({})", found.name, found.address)?;
        return Ok(found.clone());
    }
    if renderers.is_empty() {
        Err(fail("no renderers found on the network"))
    } else {
        let names: Vec<&str> = renderers.iter().map(|r| r.name.as_str()).collect();
        Err(fail(format!(
            "no renderer matches \"{}\"; found: {}",
            args.device,
            names.join(", ")
        )))
    }
}
