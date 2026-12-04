//! Terminal UI of Cacofone Streamer: pick a renderer and a radio station, then play, pause,
//! stop and change the volume with the keyboard.

mod app;
mod glyphs;
mod ui;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEvent, KeyEventKind};
use streamer_core::playlist::{self, MAX_PLAYLIST_BYTES, Station};
use streamer_core::renderer::{self, Renderer, discover_renderers};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use app::{App, Command, Msg, Playing};

/// How long a search for renderers takes.
const SCAN_TIME: Duration = Duration::from_secs(4);
/// How often the state of the renderer is read.
const REFRESH_EVERY: Duration = Duration::from_secs(2);

/// Plays radio stations on speakers and receivers on your network.
#[derive(Debug, Parser)]
#[command(name = "streamer-tui", version, about)]
struct Args {
    /// M3U playlist with the radio stations
    #[arg(
        long,
        value_name = "FILE",
        default_value = "stations/wiim-custom-stations-flac.m3u"
    )]
    playlist: PathBuf,

    /// Use this renderer without asking: its name (or part of it) or its UUID
    #[arg(long, short, value_name = "NAME_OR_UUID")]
    device: Option<String>,

    /// Draw plain ASCII symbols instead of Unicode ones
    #[arg(long)]
    ascii: bool,
}

fn load_stations(path: &PathBuf) -> Result<Vec<Station>, String> {
    let size = std::fs::metadata(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?
        .len();
    if size > MAX_PLAYLIST_BYTES as u64 {
        return Err(format!("{} is too large", path.display()));
    }
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    playlist::parse_m3u(&text).map_err(|e| format!("{}: {e}", path.display()))
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args = Args::parse();
    let stations = match load_stations(&args.playlist) {
        Ok(stations) => stations,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut terminal = ratatui::init();
    let mut app = App::new(stations, args.device);
    if args.ascii {
        app.glyphs = glyphs::Glyphs::ASCII;
    }
    let result = run(&mut terminal, app).await;
    ratatui::restore();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run(terminal: &mut DefaultTerminal, mut app: App) -> std::io::Result<()> {
    let (msg_tx, mut msg_rx) = unbounded_channel::<Msg>();
    let (key_tx, mut key_rx) = unbounded_channel::<Option<KeyEvent>>();
    // the terminal can only be read by blocking, so that is done on a thread of its own
    std::thread::spawn(move || {
        loop {
            match event::poll(Duration::from_millis(250)) {
                Ok(true) => {}
                Ok(false) if key_tx.is_closed() => return,
                Ok(false) => continue,
                Err(_) => return,
            }
            let sent = match event::read() {
                Ok(Event::Key(key)) if key.kind == KeyEventKind::Press => key_tx.send(Some(key)),
                // a resize or a key release: only the screen needs drawing again
                Ok(_) => key_tx.send(None),
                Err(_) => return,
            };
            if sent.is_err() {
                return;
            }
        }
    });

    let stations = Arc::new(app.stations.clone());
    let mut refreshing = false;
    let mut ticker = tokio::time::interval(REFRESH_EVERY);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut pending = vec![Command::Scan];

    loop {
        for command in pending.drain(..) {
            if command == Command::Refresh {
                if refreshing {
                    continue;
                }
                refreshing = true;
            }
            spawn(command, &app, &stations, &msg_tx);
        }
        terminal.draw(|frame| ui::draw(frame, &app))?;
        if app.should_quit {
            return Ok(());
        }
        tokio::select! {
            key = key_rx.recv() => match key {
                Some(Some(key)) => pending = app.on_key(key),
                Some(None) => {}
                None => return Ok(()),
            },
            Some(msg) = msg_rx.recv() => {
                if matches!(msg, Msg::Status { .. }) {
                    refreshing = false;
                }
                pending = app.on_msg(msg);
            }
            _ = ticker.tick() => {
                if app.active_renderer().is_some() {
                    pending = vec![Command::Refresh];
                }
            }
        }
    }
}

/// Runs a command in the background; its answer arrives as a [`Msg`].
fn spawn(command: Command, app: &App, stations: &Arc<Vec<Station>>, tx: &UnboundedSender<Msg>) {
    let tx = tx.clone();
    if command == Command::Scan {
        tokio::spawn(async move {
            let result = discover_renderers(SCAN_TIME, None)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(Msg::Scanned(result));
        });
        return;
    }
    let Some(renderer) = app.active_renderer().cloned() else {
        return;
    };
    let stations = Arc::clone(stations);
    tokio::spawn(async move {
        let msg = execute(command, renderer, &stations).await;
        let _ = tx.send(msg);
    });
}

async fn execute(command: Command, renderer: Renderer, stations: &[Station]) -> Msg {
    let failed = |what: &str, e: &dyn std::fmt::Display| Msg::Failed(format!("{what}: {e}"));
    let transport = &renderer.transport;
    match command {
        Command::Play(station) => match renderer.play_station(&station).await {
            Ok(playback) => {
                let mut text = format!("Playing {}", station.name);
                if let Some(note) = playback.note() {
                    text.push_str(&format!(" ({note})"));
                }
                Msg::Playing { text, playback }
            }
            Err(e) => failed("Cannot start playback", &e),
        },
        Command::Pause => match transport.pause().await {
            Ok(()) => Msg::Done("Paused".to_string()),
            Err(e) => failed("Cannot pause", &e),
        },
        Command::Resume => match renderer::resume(transport, stations).await {
            Ok(()) => Msg::Done("Playing".to_string()),
            Err(e) => failed("Cannot start playback", &e),
        },
        Command::Stop => match transport.stop().await {
            Ok(()) => Msg::Stopped,
            Err(e) => failed("Cannot stop", &e),
        },
        Command::Volume(step) => {
            let Some(control) = &renderer.volume else {
                return Msg::Failed("This renderer has no volume control".to_string());
            };
            let current = match control.volume().await {
                Ok(volume) => volume,
                Err(e) => return failed("Cannot read the volume", &e),
            };
            let target = u8::try_from((i16::from(current) + step).clamp(0, 100)).unwrap_or(0);
            match control.set_volume(target).await {
                Ok(()) => Msg::Done(format!("Volume {target}")),
                Err(e) => failed("Cannot set the volume", &e),
            }
        }
        Command::Mute(muted) => {
            let Some(control) = &renderer.volume else {
                return Msg::Failed("This renderer has no volume control".to_string());
            };
            match control.set_muted(muted).await {
                Ok(()) => Msg::Done(if muted { "Muted" } else { "Unmuted" }.to_string()),
                Err(e) => failed("Cannot change mute", &e),
            }
        }
        Command::Refresh => {
            let result = read_state(&renderer, stations).await;
            Msg::Status {
                uuid: renderer.uuid.clone(),
                result,
            }
        }
        // handled by `spawn`
        Command::Scan => Msg::Failed("unexpected command".to_string()),
    }
}

async fn read_state(renderer: &Renderer, stations: &[Station]) -> Result<Playing, String> {
    let status = renderer
        .transport
        .status()
        .await
        .map_err(|e| format!("Cannot read the state: {e}"))?;
    // volume is optional: some renderers have none or refuse it
    let (volume, muted) = match &renderer.volume {
        Some(control) => (control.volume().await.ok(), control.muted().await.ok()),
        None => (None, None),
    };
    let known = status
        .uri
        .as_deref()
        .and_then(|uri| stations.iter().find(|s| s.url == uri));
    Ok(Playing {
        state: status.state,
        title: known.map(|s| s.name.clone()).or(status.title),
        quality: known.and_then(|s| s.description.clone()),
        container: known.and_then(|s| s.container.clone()),
        uri: status.uri,
        position: status.position,
        duration: status.duration,
        volume,
        muted,
    })
}
