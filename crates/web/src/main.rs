//! Web interface of Cacofone Streamer: pick a renderer and a radio station in a browser, then
//! play, pause, stop and change the volume.
//!
//! This file holds the arguments and the start. What plays, and what the commands do on the
//! network, are the core's player; [`engine`] runs it, [`view`] reads what the page shows from it,
//! [`notice`] has the words for what it tells, and [`server`] serves the page and takes its
//! requests.

mod engine;
mod notice;
mod server;
mod view;

use std::future::IntoFuture;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::Parser;
use streamer_core::player::{Effects, Player};
use streamer_core::playlist;
use streamer_core::session::{HandoffMode, PcmOptions};
use tokio::sync::{mpsc, watch};

/// Plays radio stations on speakers and receivers on your network, from a browser.
#[derive(Debug, Parser)]
#[command(name = "streamer-web", version, about)]
struct Args {
    /// M3U playlist with the radio stations
    #[arg(
        long,
        value_name = "FILE",
        default_value = "stations/cacofone-hifi-radio.m3u"
    )]
    playlist: PathBuf,

    /// The address to serve the page at. The default is reached from the device that runs Streamer only: give
    /// 0.0.0.0:8080 to reach it from other devices of the network
    #[arg(long, value_name = "ADDRESS", default_value = "127.0.0.1:8080")]
    listen: SocketAddr,

    /// Open the page in the default browser once the server is up
    #[arg(long)]
    open: bool,

    /// Use this renderer without asking: its name (or part of it) or its UUID
    #[arg(long, short, value_name = "NAME_OR_UUID")]
    device: Option<String>,

    /// The folder with the station logos, which `scripts/fetch-logos.py` fetches beforehand: the
    /// page never loads a logo from another site
    #[arg(long, value_name = "DIR", default_value = "stations/logos")]
    logos: PathBuf,

    /// The configuration file, which keeps the renderer that was used last so that the next start
    /// does not have to search for it (default: the user's configuration folder of the system)
    #[arg(long, value_name = "FILE")]
    config: Option<PathBuf>,

    /// Write what the program does (and what the relay does) to this file, for finding problems
    #[arg(long, value_name = "FILE")]
    log: Option<PathBuf>,

    /// Every station is decoded here: wait for this many seconds of audio before it is played
    /// or switched to, and keep up to four times as much
    #[arg(long, default_value_t = 5, value_name = "SECONDS", value_parser = clap::value_parser!(u64).range(0..=60))]
    buffer: u64,

    /// How the renderer is told the station, its logo and the song: `gapless` gives it the
    /// stream again as its next stream at each switch and each new song, `fresh` starts the new
    /// station on the renderer at a switch, `off` tells it "Cacofone" once and nothing else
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

/// The addresses to open the page at. When the server listens on every address, 0.0.0.0 is not
/// one to type, so the addresses of this computer on the network are given instead.
fn page_urls(listening: SocketAddr) -> Vec<String> {
    if !listening.ip().is_unspecified() {
        return vec![format!("http://{listening}/")];
    }
    let mut urls = vec![format!("http://localhost:{}/", listening.port())];
    if let Ok(interfaces) = streamer_core::ssdp::socket::list_interfaces(None) {
        urls.extend(
            interfaces
                .iter()
                .map(|i| format!("http://{}:{}/  ({})", i.addr, listening.port(), i.name)),
        );
    }
    urls
}

/// Opens `url` in the default browser of the system. A failure is only reported: the page can
/// still be opened by hand.
fn open_browser(url: &str) {
    #[cfg(target_os = "windows")]
    let result = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn();
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg(url).spawn();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let result = std::process::Command::new("xdg-open").arg(url).spawn();
    if let Err(error) = result {
        eprintln!("warning: could not open the browser: {error}");
    }
}

/// Sets up the log: to the file that was asked for, or warnings to the terminal.
fn init_logging(file: Option<&std::path::Path>) -> Result<(), String> {
    let log = tracing_subscriber::fmt();
    let _ = match file {
        Some(path) => log
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(std::sync::Mutex::new(std::fs::File::create(path).map_err(
                |error| format!("cannot write {}: {error}", path.display()),
            )?))
            .with_ansi(false)
            .try_init(),
        None => log
            .with_max_level(tracing::Level::WARN)
            .with_writer(std::io::stderr)
            .try_init(),
    };
    Ok(())
}

/// The player, with the behaviour of this interface and what the configuration file holds.
fn build_player(stations: Vec<streamer_core::playlist::Station>, args: &Args) -> Player {
    let config_path = args
        .config
        .clone()
        .or_else(streamer_core::config::default_config_path);
    let mut player = Player::new(stations, args.device.clone())
        .with_one_change_at_a_time()
        .with_failure_lines()
        .with_fifo_pause(streamer_core::limits::Limits::default())
        .with_config_path(config_path.clone());
    if let Some(path) = &config_path {
        match streamer_core::config::Config::load(path) {
            Ok(config) => {
                player = player
                    .with_known_formats(config.formats)
                    .with_saved_renderer(config.renderer)
                    .with_saved_station(config.station, false);
            }
            Err(error) => eprintln!("warning: ignoring the configuration: {error}"),
        }
    }
    player
}

/// Tells where the page is, and gives the logos to the speakers when they can reach this server.
fn announce(listener: &tokio::net::TcpListener, args: &Args) {
    let address = listener.local_addr().unwrap_or(args.listen);
    // a renderer can load the logos from here only when the page is reached from the network
    if !address.ip().is_loopback() {
        streamer_core::logos::serve(address.port(), args.logos.clone());
    }
    let urls = page_urls(address);
    for url in &urls {
        println!("Cacofone Streamer is at {url}");
    }
    println!("(Ctrl-C to quit)");
    // the first address is the one of this computer: 0.0.0.0 is not an address to open
    if let (true, Some(url)) = (args.open, urls.first()) {
        open_browser(url);
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args = Args::parse();
    let stations = match playlist::load(&args.playlist) {
        Ok(stations) => stations,
        // the list cannot be loaded: the server starts with an empty one and tries again when the
        // file changes (S4)
        Err(error) => {
            eprintln!("warning: {error}; starting without stations");
            Vec::new()
        }
    };
    if let Err(error) = init_logging(args.log.as_deref()) {
        eprintln!("error: {error}");
        return ExitCode::FAILURE;
    }

    let player = build_player(stations, &args);
    let options = PcmOptions {
        prefill: Duration::from_secs(args.buffer),
        handoff: args.handoff.into(),
        ..PcmOptions::default()
    };

    let listener = match tokio::net::TcpListener::bind(args.listen).await {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("error: cannot listen on {}: {error}", args.listen);
            return ExitCode::FAILURE;
        }
    };
    let (requests, received) = mpsc::channel(32);
    let (view_tx, view) = watch::channel(view::View::default());
    let (stations_tx, stations) = watch::channel(player.stations().to_vec());
    let effects = Effects::new(&player, args.playlist.clone(), options);
    let engine = tokio::spawn(engine::run(
        player,
        effects,
        received,
        engine::Published {
            view: view_tx,
            stations: stations_tx,
        },
        Some(args.playlist.clone()),
    ));
    let app = server::router(server::Shared {
        requests,
        view,
        stations,
        logos: args.logos.clone(),
    });
    announce(&listener, &args);
    // the streams of changes that pages keep open never end by themselves: Ctrl-C ends the
    // server without waiting for them
    let served = tokio::select! {
        served = axum::serve(listener, app).into_future() => served,
        _ = tokio::signal::ctrl_c() => Ok(()),
    };
    engine.abort();
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_that_is_given_is_the_one_to_open() {
        let address: SocketAddr = "127.0.0.1:8080".parse().unwrap();
        assert_eq!(page_urls(address), ["http://127.0.0.1:8080/"]);
    }

    #[test]
    fn listening_on_every_address_gives_one_to_type_instead_of_0_0_0_0() {
        let address: SocketAddr = "0.0.0.0:9000".parse().unwrap();
        let urls = page_urls(address);
        assert_eq!(urls[0], "http://localhost:9000/");
        assert!(urls.iter().all(|u| !u.contains("0.0.0.0")), "{urls:?}");
    }

    fn args(more: &[&str]) -> Args {
        let mut all = vec!["streamer-web"];
        all.extend_from_slice(more);
        Args::parse_from(all)
    }

    #[test]
    fn by_default_the_page_is_for_this_computer_only() {
        let args = args(&[]);
        assert_eq!(args.listen, "127.0.0.1:8080".parse().unwrap());
        assert_eq!(args.buffer, 5);
        assert!(!args.open && args.device.is_none() && args.log.is_none());
        assert!(matches!(args.handoff, HandoffArg::Gapless));
    }

    #[test]
    fn a_handoff_names_the_way_the_renderer_is_told() {
        assert_eq!(
            HandoffMode::from(HandoffArg::Fresh),
            HandoffMode::FreshStart
        );
        assert_eq!(HandoffMode::from(HandoffArg::Gapless), HandoffMode::Gapless);
        assert_eq!(HandoffMode::from(HandoffArg::Off), HandoffMode::Off);
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("web-main-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_player_takes_what_the_configuration_file_holds() {
        let dir = folder("config");
        let file = dir.join("config.toml");
        std::fs::write(&file, "[formats.u1]\nrate = 96000\nbits = 24\n").unwrap();
        let mut player = build_player(Vec::new(), &args(&["--config", file.to_str().unwrap()]));
        player
            .renderers_mut()
            .push(crate::view::tests::speaker("Kitchen", "u1"));
        assert_eq!(
            player.format_limit(0).map(|f| (f.rate, f.bits)),
            Some((96_000, 24))
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_configuration_that_cannot_be_read_is_ignored() {
        let dir = folder("badconfig");
        let file = dir.join("config.toml");
        std::fs::write(&file, "this is [not toml").unwrap();
        let player = build_player(Vec::new(), &args(&["--config", file.to_str().unwrap()]));
        assert!(player.renderers().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_log_file_that_cannot_be_written_is_an_error_and_one_that_can_is_created() {
        let error = init_logging(Some(std::path::Path::new("/no/such/folder/log.txt")));
        assert!(
            error
                .unwrap_err()
                .contains("cannot write /no/such/folder/log.txt")
        );
        let dir = folder("log");
        assert!(init_logging(Some(&dir.join("log.txt"))).is_ok());
        assert!(dir.join("log.txt").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn the_address_is_told_and_the_logos_are_given_out_only_when_the_page_is_on_the_network()
    {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        // on this computer only: nothing is given out, and nothing is opened
        announce(&listener, &args(&[]));
    }
}
