//! Terminal UI of Cacofone Streamer: pick a renderer and a radio station, then play, pause,
//! stop and change the volume with the keyboard.
//!
//! This file holds the arguments and the start. The state and what the keys do are in [`app`],
//! the drawing in [`ui`] and the event loop in [`runtime`]. What plays and what the commands do
//! on the network are the core's player.

mod app;
mod glyphs;
mod runtime;
mod ui;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::Parser;
use streamer_core::playlist;
use streamer_core::session::{HandoffMode, PcmOptions};

use app::App;

/// Plays radio stations on speakers and receivers on your network.
#[derive(Debug, Parser)]
#[command(name = "streamer-tui", version, about)]
struct Args {
    /// M3U playlist with the radio stations
    #[arg(
        long,
        value_name = "FILE",
        default_value = "stations/cacofone-hifi-radio.m3u"
    )]
    playlist: PathBuf,

    /// Use this renderer without asking: its name (or part of it) or its UUID
    #[arg(long, short, value_name = "NAME_OR_UUID")]
    device: Option<String>,

    /// The configuration file, which keeps the renderer that was used last so that the next start
    /// does not have to search for it (default: the user's configuration folder of the system)
    #[arg(long, value_name = "FILE")]
    config: Option<PathBuf>,

    /// Do not start the station that was started last when the program starts
    #[arg(long)]
    no_autoplay: bool,

    /// Write what the program does (and what the relay does) to this file, for finding problems
    #[arg(long, value_name = "FILE")]
    log: Option<PathBuf>,

    /// Draw plain ASCII symbols instead of Unicode ones
    #[arg(long)]
    ascii: bool,

    /// Every station is decoded here: wait for this many seconds of audio before it is played
    /// or switched to, and keep up to four times as much
    #[arg(long, default_value_t = 5, value_name = "SECONDS", value_parser = clap::value_parser!(u64).range(0..=60))]
    buffer: u64,

    /// Do not hand a station straight to the renderer when it can play it as it is: every
    /// station then goes through this computer (decoded, and sent as WAV)
    #[arg(long)]
    no_direct: bool,

    /// How the renderer is told the station, its logo and the song: `gapless` gives it the
    /// stream again as its next stream at each switch and each new song (no silence, and a
    /// renderer keeps showing the format), `fresh` starts the new station on the renderer at a
    /// switch (a short silence; songs only in this program), `off` tells it "Cacofone" once and
    /// nothing else
    #[arg(long, value_enum, default_value_t = HandoffArg::Gapless)]
    handoff: HandoffArg,
}

/// How the renderer is told about a new station: see `--handoff`.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum HandoffArg {
    Fresh,
    Gapless,
    Off,
}

impl From<HandoffArg> for HandoffMode {
    fn from(arg: HandoffArg) -> HandoffMode {
        match arg {
            HandoffArg::Fresh => HandoffMode::FreshStart,
            HandoffArg::Gapless => HandoffMode::Gapless,
            HandoffArg::Off => HandoffMode::Off,
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args = Args::parse();
    let stations = match playlist::load(&args.playlist) {
        Ok(stations) => stations,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::FAILURE;
        }
    };
    if let Some(path) = &args.log {
        // the screen belongs to the interface, so the log goes to a file
        let file = match std::fs::File::create(path) {
            Ok(file) => file,
            Err(error) => {
                eprintln!("error: cannot write {}: {error}", path.display());
                return ExitCode::FAILURE;
            }
        };
        let _ = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(std::sync::Mutex::new(file))
            .with_ansi(false)
            .try_init();
        tracing::debug!(version = env!("CARGO_PKG_VERSION"), "streamer-tui starts");
    }
    let mut terminal = ratatui::init();
    let config_path = args
        .config
        .clone()
        .or_else(streamer_core::config::default_config_path);
    let mut app = App::new(stations, args.device).with_config_path(config_path.clone());
    if let Some(path) = &config_path {
        match streamer_core::config::Config::load(path) {
            Ok(config) => {
                app = app
                    .with_known_formats(config.formats)
                    .with_saved_renderer(config.renderer)
                    .with_saved_station(config.station, !args.no_autoplay);
            }
            Err(error) => {
                tracing::debug!(%error, "the configuration could not be read");
                app.error(format!("Ignoring the configuration: {error}"));
            }
        }
    }
    if args.ascii {
        app.glyphs = glyphs::Glyphs::ASCII;
    }
    let options = PcmOptions {
        prefill: Duration::from_secs(args.buffer),
        handoff: args.handoff.into(),
        direct: !args.no_direct,
        ..PcmOptions::default()
    };
    let result = runtime::run(&mut terminal, app, &args.playlist, options).await;
    ratatui::restore();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
