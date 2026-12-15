//! The `stations`, `play`, `stop` and `status` commands, and the search for a renderer that all
//! commands share.

use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;
use streamer_core::budget::Budget;

use clap::Args;
use streamer_core::formats::FormatCaps;
use streamer_core::playlist::{self, Station};
use streamer_core::renderer::{Renderer, discover_renderers};
use streamer_core::session::PcmOptions;

use crate::discover::CliError;

/// Where the stations are read from when `--playlist` is not given.
pub(crate) const DEFAULT_PLAYLIST: &str = "stations/cacofone-hifi-radio.m3u";

#[derive(Debug, Clone, Args)]
pub(crate) struct PlaylistArgs {
    /// M3U playlist with the radio stations
    #[arg(long, value_name = "FILE", default_value = DEFAULT_PLAYLIST)]
    pub playlist: PathBuf,
}

#[derive(Debug, Clone, Args)]
pub(crate) struct DeviceArgs {
    /// The renderer to use: its name (or part of it) or its UUID
    #[arg(long, short, value_name = "NAME_OR_UUID")]
    pub device: String,

    /// How long to search for the renderer, in seconds
    #[arg(long, default_value_t = 4, value_parser = clap::value_parser!(u64).range(1..=60))]
    pub timeout: u64,
}

#[derive(Debug, Clone, Args)]
pub(crate) struct PlayArgs {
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

    /// Give the renderer the station's own address, and let it fetch the stream itself, instead
    /// of sending it through Streamer as WAV
    #[arg(long)]
    pub direct: bool,
}

#[derive(Debug, Clone, Args)]
pub(crate) struct StopArgs {
    #[command(flatten)]
    pub device: DeviceArgs,
}

#[derive(Debug, Clone, Args)]
pub(crate) struct StatusArgs {
    #[command(flatten)]
    pub device: DeviceArgs,

    /// M3U playlist used to name the station being played
    #[command(flatten)]
    pub playlist: PlaylistArgs,

    /// Print one JSON object instead of text
    #[arg(long)]
    pub json: bool,
}

pub(crate) fn fail(message: impl Into<String>) -> CliError {
    CliError::Message(message.into())
}

fn load(args: &PlaylistArgs) -> Result<Vec<Station>, CliError> {
    playlist::load(&args.playlist).map_err(|e| fail(e.to_string()))
}

/// Lists the stations of the playlist.
pub(crate) fn stations<O: Write>(args: &PlaylistArgs, out: &mut O) -> Result<(), CliError> {
    let stations = load(args)?;
    let width = stations.len().to_string().len();
    for (i, station) in stations.iter().enumerate() {
        let quality = station.quality();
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

/// The station that was asked for, found before the network is searched so that a wrong name
/// fails at once.
fn station_asked_for(args: &PlayArgs) -> Result<Option<Station>, CliError> {
    let Some(query) = &args.station else {
        return Ok(None);
    };
    let stations = load(&args.playlist)?;
    playlist::find_station(&stations, query)
        .cloned()
        .map(Some)
        .ok_or_else(|| {
            fail(format!(
                "no single station matches \"{query}\" (see `streamer stations`)"
            ))
        })
}

/// Sends a station to a renderer and starts it, or resumes what is already loaded.
pub(crate) async fn play<O: Write>(args: &PlayArgs, out: &mut O) -> Result<(), CliError> {
    let station = station_asked_for(args)?;
    let renderer = find_renderer(&args.device, out).await?;
    play_on(&renderer, station.as_ref(), args, out).await
}

async fn play_on<O: Write>(
    renderer: &Renderer,
    station: Option<&Station>,
    args: &PlayArgs,
    out: &mut O,
) -> Result<(), CliError> {
    match station {
        Some(station) => {
            // a station that the renderer plays as it is, is given to it
            if args.direct {
                return play_direct_on(renderer, station, out).await;
            }
            relay_to(renderer, station, args, Budget::start(), out).await
        }
        None => {
            let known = load(&args.playlist).unwrap_or_default();
            resume_on(renderer, &known, out).await
        }
    }
}

/// Decodes the station here and sends it to the renderer, for as long as it plays.
async fn relay_to<O: Write>(
    renderer: &Renderer,
    station: &Station,
    args: &PlayArgs,
    budget: Budget,
    out: &mut O,
) -> Result<(), CliError> {
    let options = PcmOptions {
        prefill: Duration::from_secs(args.buffer),
        ..PcmOptions::default()
    };
    // the command line keeps nothing between runs: what is found out lives for this one
    let caps = FormatCaps::new();
    let session = renderer
        .start_pcm(station, &options, &caps, budget, &|_| {}, &|| {})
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
    keep_relaying(renderer).await;
    let _ = renderer.transport.stop().await;
    drop(session);
    writeln!(out, "Stopped")?;
    Ok(())
}

/// Resumes what is loaded; a live stream is loaded again (see `resume`).
async fn resume_on<O: Write>(
    renderer: &Renderer,
    known: &[Station],
    out: &mut O,
) -> Result<(), CliError> {
    streamer_core::renderer::resume(&renderer.transport, known)
        .await
        .map_err(|e| fail(format!("cannot start playback: {e}")))?;
    writeln!(out, "Playing")?;
    Ok(())
}

/// Gives the renderer the station's own address, and lets it fetch the stream itself.
async fn play_direct_on<O: Write>(
    renderer: &Renderer,
    station: &Station,
    out: &mut O,
) -> Result<(), CliError> {
    match renderer.play_direct(station, Budget::start()).await {
        Ok(()) => {
            writeln!(out, "Playing {}", station.name)?;
            writeln!(out, "Note: the renderer fetches the stream itself.")?;
            Ok(())
        }
        Err(error) => Err(fail(format!(
            "the renderer would not play it itself ({error}); leave out --direct to send it through Streamer"
        ))),
    }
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
            match renderer.transport.state().await {
                Ok(state) if state.is_idle() => stopped += 1,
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
pub(crate) async fn stop<O: Write>(args: &StopArgs, out: &mut O) -> Result<(), CliError> {
    stop_on(&find_renderer(&args.device, out).await?, out).await
}

async fn stop_on<O: Write>(renderer: &Renderer, out: &mut O) -> Result<(), CliError> {
    renderer
        .transport
        .stop()
        .await
        .map_err(|e| fail(format!("cannot stop playback: {e}")))?;
    writeln!(out, "Stopped")?;
    Ok(())
}

/// Shows what a renderer is playing.
pub(crate) async fn status<O: Write, E: Write>(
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
    status_on(&renderer, &args.playlist, args.json, out).await
}

async fn status_on<O: Write>(
    renderer: &Renderer,
    playlist: &PlaylistArgs,
    json: bool,
    out: &mut O,
) -> Result<(), CliError> {
    let status = renderer
        .transport
        .status()
        .await
        .map_err(|e| fail(format!("cannot read the status: {e}")))?;
    // the playlist is optional here: without it the title or the URL is shown
    let station = load(playlist).ok().and_then(|stations| {
        let uri = status.uri.as_deref()?;
        playlist::find_by_url(&stations, uri).cloned()
    });
    // volume is optional: some renderers have no RenderingControl or refuse it
    let (volume, muted) = match &renderer.volume {
        Some(control) => (control.volume().await.ok(), control.muted().await.ok()),
        None => (None, None),
    };
    if json {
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
pub(crate) async fn find_renderer<O: Write>(
    args: &DeviceArgs,
    out: &mut O,
) -> Result<Renderer, CliError> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::speaker;

    fn jazz() -> Station {
        Station {
            name: "Jazz FM".to_string(),
            url: "http://example.org/jazz".to_string(),
            ..Station::default()
        }
    }

    /// A playlist argument for a file that is not there.
    fn no_playlist() -> PlaylistArgs {
        PlaylistArgs {
            playlist: PathBuf::from("/no/such/playlist.m3u"),
        }
    }

    #[tokio::test]
    async fn a_speaker_is_stopped_and_a_refusal_is_told() {
        let (renderer, speaker) = speaker(false, 10);
        *speaker.state.lock().unwrap() = "PLAYING";
        let mut out = Vec::new();
        stop_on(&renderer, &mut out).await.unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "Stopped\n");
        assert_eq!(*speaker.state.lock().unwrap(), "STOPPED");

        let (refusing, _) = speaker_refusing();
        let error = stop_on(&refusing, &mut Vec::new()).await.unwrap_err();
        assert!(error.to_string().contains("cannot stop playback"));
    }

    fn speaker_refusing() -> (Renderer, std::sync::Arc<crate::testing::Speaker>) {
        speaker(true, 0)
    }

    #[tokio::test]
    async fn the_status_is_told_as_text_with_what_the_speaker_holds() {
        let (renderer, speaker) = speaker(false, 30);
        *speaker.state.lock().unwrap() = "PLAYING";
        *speaker.uri.lock().unwrap() = "http://example.org/jazz".to_string();
        let mut out = Vec::new();
        status_on(&renderer, &no_playlist(), false, &mut out)
            .await
            .unwrap();
        let shown = String::from_utf8(out).unwrap();
        assert!(shown.contains("State:   PLAYING"), "{shown}");
        assert!(
            shown.contains("Stream:  http://example.org/jazz"),
            "{shown}"
        );
        assert!(shown.contains("Time:    0:01:00"), "{shown}");
        assert!(shown.contains("Volume:  30"), "{shown}");
        *speaker.muted.lock().unwrap() = true;
        let mut out = Vec::new();
        status_on(&renderer, &no_playlist(), false, &mut out)
            .await
            .unwrap();
        assert!(
            String::from_utf8(out)
                .unwrap()
                .contains("Volume:  30 (muted)")
        );
    }

    #[tokio::test]
    async fn the_status_is_one_json_object_and_names_the_station_of_the_playlist() {
        let dir = std::env::temp_dir().join(format!("streamer-status-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("stations.m3u");
        std::fs::write(
            &file,
            "#EXTM3U\n#EXTINF:-1,Jazz FM\nhttp://example.org/jazz\n",
        )
        .unwrap();
        let (renderer, speaker) = speaker(false, 30);
        *speaker.uri.lock().unwrap() = "http://example.org/jazz".to_string();
        let mut out = Vec::new();
        let playlist = PlaylistArgs { playlist: file };
        status_on(&renderer, &playlist, true, &mut out)
            .await
            .unwrap();
        let value: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(value["station"], "Jazz FM");
        assert_eq!(value["volume"], 30);
        assert_eq!(value["state"], "STOPPED");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn a_speaker_that_cannot_be_read_says_so() {
        let (renderer, _) = speaker_refusing();
        let error = status_on(&renderer, &no_playlist(), false, &mut Vec::new())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("cannot read the status"));
    }

    #[tokio::test]
    async fn what_is_loaded_is_resumed_and_a_refusal_is_told() {
        let (renderer, speaker) = speaker(false, 30);
        *speaker.uri.lock().unwrap() = "http://example.org/jazz".to_string();
        let mut out = Vec::new();
        resume_on(&renderer, &[jazz()], &mut out).await.unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "Playing\n");
        assert_eq!(*speaker.state.lock().unwrap(), "PLAYING");

        let (refusing, _) = speaker_refusing();
        let error = resume_on(&refusing, &[], &mut Vec::new())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("cannot start playback"));
    }

    #[tokio::test]
    async fn a_speaker_that_would_not_play_the_station_itself_is_told_to_leave_out_direct() {
        let (refusing, _) = speaker_refusing();
        let error = play_direct_on(&refusing, &jazz(), &mut Vec::new())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("leave out --direct"), "{error}");
    }

    #[tokio::test]
    async fn a_speaker_that_plays_the_station_itself_is_told_it_does() {
        let (renderer, speaker) = speaker(false, 30);
        let mut out = Vec::new();
        play_direct_on(&renderer, &jazz(), &mut out).await.unwrap();
        let shown = String::from_utf8(out).unwrap();
        assert!(shown.contains("Playing Jazz FM") && shown.contains("fetches the stream itself"));
        assert_eq!(*speaker.uri.lock().unwrap(), "http://example.org/jazz");
    }

    #[tokio::test]
    async fn a_track_with_a_length_shows_the_time_as_position_and_length() {
        let (renderer, speaker) = speaker(false, 30);
        *speaker.duration.lock().unwrap() = Some("0:03:00");
        let mut out = Vec::new();
        status_on(&renderer, &no_playlist(), false, &mut out)
            .await
            .unwrap();
        assert!(
            String::from_utf8(out)
                .unwrap()
                .contains("Time:    0:01:00 / 0:03:00")
        );
    }

    #[tokio::test]
    async fn the_status_names_the_station_from_the_playlist() {
        let dir = std::env::temp_dir().join(format!("streamer-status-name-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("stations.m3u");
        std::fs::write(
            &file,
            "#EXTM3U\n#EXTINF:-1,Jazz FM\nhttp://example.org/jazz\n",
        )
        .unwrap();
        let (renderer, speaker) = speaker(false, 30);
        *speaker.uri.lock().unwrap() = "http://example.org/jazz".to_string();
        let mut out = Vec::new();
        status_on(&renderer, &PlaylistArgs { playlist: file }, false, &mut out)
            .await
            .unwrap();
        assert!(String::from_utf8(out).unwrap().contains("Playing: Jazz FM"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_station_that_is_not_ok_is_listed_with_its_status_and_the_others_with_their_container() {
        let dir = std::env::temp_dir().join(format!("streamer-list-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("stations.m3u");
        std::fs::write(
            &file,
            "#EXTM3U\n#EXTINF:-1 x-status=\"dead\",Gone FM\nhttp://example.org/gone\n#EXTINF:-1 x-container=\"Ogg FLAC\" x-status=\"ok\",Fine FM\nhttp://example.org/fine\n",
        )
        .unwrap();
        let mut out = Vec::new();
        stations(&PlaylistArgs { playlist: file }, &mut out).unwrap();
        let shown = String::from_utf8(out).unwrap();
        assert!(shown.contains("Gone FM  [dead]"), "{shown}");
        assert!(shown.contains("Fine FM  [Ogg FLAC]"), "{shown}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The speaker is idle at every look: the relay is let go after two looks, five seconds
    /// apart (the clock is paused, so this costs nothing).
    #[tokio::test(start_paused = true)]
    async fn the_relay_is_kept_until_the_speaker_has_been_stopped_from_somewhere_else() {
        let (renderer, _) = speaker(false, 30);
        let started = tokio::time::Instant::now();
        keep_relaying(&renderer).await;
        assert_eq!(started.elapsed(), Duration::from_secs(10));
    }

    fn play_args(station: Option<&str>, playlist: &std::path::Path, direct: bool) -> PlayArgs {
        let mut args = vec!["play".to_string()];
        args.extend(station.map(String::from));
        args.extend(["--device".to_string(), "x".to_string()]);
        args.extend(["--playlist".to_string(), playlist.display().to_string()]);
        if direct {
            args.push("--direct".to_string());
        }
        #[derive(clap::Parser)]
        struct Cli {
            #[command(flatten)]
            play: PlayArgs,
        }
        <Cli as clap::Parser>::parse_from(args).play
    }

    fn playlist_file(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("streamer-play-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("stations.m3u");
        std::fs::write(
            &file,
            "#EXTM3U\n#EXTINF:-1,Jazz FM\nhttp://example.org/jazz\n",
        )
        .unwrap();
        file
    }

    #[test]
    fn a_station_is_found_by_part_of_its_name_before_the_network_is_searched() {
        let file = playlist_file("ask");
        assert!(
            station_asked_for(&play_args(None, &file, false))
                .unwrap()
                .is_none()
        );
        let found = station_asked_for(&play_args(Some("jazz"), &file, false)).unwrap();
        assert_eq!(found.unwrap().name, "Jazz FM");
        let error = station_asked_for(&play_args(Some("polka"), &file, false)).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("no single station matches \"polka\""),
            "{error}"
        );
    }

    #[tokio::test]
    async fn play_without_a_station_resumes_and_with_direct_gives_the_speaker_the_address() {
        let file = playlist_file("on");
        let (renderer, speaker) = speaker(false, 30);
        let mut out = Vec::new();
        play_on(&renderer, None, &play_args(None, &file, false), &mut out)
            .await
            .unwrap();
        assert!(String::from_utf8(out).unwrap().contains("Playing"));
        let jazz = Station {
            name: "Jazz FM".to_string(),
            url: "http://example.org/jazz".to_string(),
            ..Station::default()
        };
        let mut out = Vec::new();
        play_on(
            &renderer,
            Some(&jazz),
            &play_args(None, &file, true),
            &mut out,
        )
        .await
        .unwrap();
        let shown = String::from_utf8(out).unwrap();
        assert!(
            shown.contains("the renderer fetches the stream itself"),
            "{shown}"
        );
        assert_eq!(*speaker.uri.lock().unwrap(), "http://example.org/jazz");
    }

    #[tokio::test]
    async fn a_station_that_cannot_be_fetched_is_not_relayed() {
        let file = playlist_file("relay");
        let (renderer, _) = speaker(false, 30);
        let nowhere = Station {
            name: "Nowhere FM".to_string(),
            url: "ftp://example.org/live".to_string(),
            ..Station::default()
        };
        let mut out = Vec::new();
        let error = relay_to(
            &renderer,
            &nowhere,
            &play_args(None, &file, false),
            Budget::of(Duration::from_millis(200)),
            &mut out,
        )
        .await
        .unwrap_err();
        assert!(
            error.to_string().contains("cannot start playback"),
            "{error}"
        );
        assert!(out.is_empty(), "nothing is said before it plays");
    }
}
