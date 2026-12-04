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
use streamer_core::check::{CheckOptions, check_stations, today, write_atomically};
use streamer_core::playlist::{self, MAX_PLAYLIST_BYTES, Station};
use streamer_core::renderer::{self, PlayOptions, Renderer, discover_renderers};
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

    /// When a stream has to be converted here, wait for this many seconds of audio before
    /// starting, and keep up to four times as much; 0 turns the buffer off
    #[arg(long, default_value_t = 5, value_name = "SECONDS", value_parser = clap::value_parser!(u64).range(0..=60))]
    buffer: u64,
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
    let options = PlayOptions::with_buffer_seconds(args.buffer);
    let result = run(&mut terminal, app, &args.playlist, options).await;
    ratatui::restore();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run(
    terminal: &mut DefaultTerminal,
    mut app: App,
    playlist: &std::path::Path,
    options: PlayOptions,
) -> std::io::Result<()> {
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

    let mut stations = Arc::new(app.stations.clone());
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
            spawn(command, &app, &stations, playlist, options, &msg_tx);
        }
        terminal.draw(|frame| ui::draw(frame, &mut app))?;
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
                let checked = matches!(msg, Msg::Checked { .. });
                if matches!(msg, Msg::Status { .. }) {
                    refreshing = false;
                }
                pending = app.on_msg(msg);
                if checked {
                    // what the renderer's state is matched against has changed
                    stations = Arc::new(app.stations.clone());
                }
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
fn spawn(
    command: Command,
    app: &App,
    stations: &Arc<Vec<Station>>,
    playlist: &std::path::Path,
    options: PlayOptions,
    tx: &UnboundedSender<Msg>,
) {
    let tx = tx.clone();
    if let Command::Check(selected) = command {
        let playlist = playlist.to_path_buf();
        tokio::spawn(async move {
            let _ = tx.send(run_check(selected, &playlist, &CheckOptions::default(), &tx).await);
        });
        return;
    }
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
        let msg = execute(command, renderer, &stations, options).await;
        let _ = tx.send(msg);
    });
}

/// Checks the streams, and records what was found in the playlist file.
async fn run_check(
    selected: Vec<(usize, Station)>,
    playlist: &std::path::Path,
    options: &CheckOptions,
    tx: &UnboundedSender<Msg>,
) -> Msg {
    let progress = tx.clone();
    let checked = match check_stations(selected, options, move |done, total| {
        let _ = progress.send(Msg::CheckProgress { done, total });
    })
    .await
    {
        Ok(checked) => checked,
        Err(error) => return Msg::CheckFailed(error.to_string()),
    };
    let ok = checked.iter().filter(|c| c.result.is_ok()).count();
    let failed = checked.len() - ok;
    let date = today();
    let updates: Vec<(String, Vec<(String, String)>)> = checked
        .iter()
        .map(|c| (c.station.url.clone(), c.attributes(&date)))
        .collect();

    // the file is read again, so that changes made outside meanwhile are not lost
    let saved = std::fs::read_to_string(playlist)
        .map_err(|e| format!("cannot read {}: {e}", playlist.display()))
        .and_then(|text| {
            let new_text = playlist::update_playlist(&text, |url| {
                updates
                    .iter()
                    .find(|(u, _)| u == url)
                    .map(|(_, a)| a.clone())
            });
            if new_text == text {
                return Ok(false);
            }
            write_atomically(playlist, &new_text)
                .map(|()| true)
                .map_err(|e| format!("cannot write {}: {e}", playlist.display()))
        });
    Msg::Checked {
        updates,
        ok,
        failed,
        saved,
    }
}

async fn execute(
    command: Command,
    renderer: Renderer,
    stations: &[Station],
    options: PlayOptions,
) -> Msg {
    let failed = |what: &str, e: &dyn std::fmt::Display| Msg::Failed(format!("{what}: {e}"));
    let transport = &renderer.transport;
    match command {
        Command::Play(station) => match renderer.play_station_with(&station, &options).await {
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
        Command::Scan | Command::Check(_) => Msg::Failed("unexpected command".to_string()),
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

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const OGG_FLAC: &[u8] = include_bytes!("../../core/tests/fixtures/flac/tone440.oga");

    /// A station that answers every request with an Ogg FLAC stream (16-bit/44.1 kHz).
    async fn station() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buffer = [0u8; 2048];
                    let _ = socket.read(&mut buffer).await;
                    let _ = socket
                        .write_all(b"HTTP/1.0 200 OK\r\nContent-Type: audio/flac\r\n\r\n")
                        .await;
                    let _ = socket.write_all(OGG_FLAC).await;
                });
            }
        });
        format!("http://127.0.0.1:{port}/live")
    }

    fn temporary_playlist(text: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "streamer-tui-check-{}-{:?}.m3u",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::write(&path, text).unwrap();
        path
    }

    #[tokio::test]
    async fn a_check_records_what_it_finds_in_the_playlist_file() {
        let url = station().await;
        let original = format!(
            "#EXTM3U\n# my comment\n#EXTINF:-1 tvg-desc=\"24-bit/96 kHz | ~900 kbps\",Test Radio\n{url}\n#EXTINF:-1,Other\nhttp://127.0.0.1:1/none\n"
        );
        let path = temporary_playlist(&original);
        let station = playlist::parse_m3u(&original).unwrap().remove(0);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let options = CheckOptions {
            measure: None,
            jobs: 2,
        };

        let msg = run_check(vec![(1, station)], &path, &options, &tx).await;
        let Msg::Checked {
            updates,
            ok,
            failed,
            saved,
        } = msg
        else {
            panic!("expected a result");
        };
        assert_eq!((ok, failed, saved), (1, 0, Ok(true)));
        assert_eq!(updates.len(), 1);

        let written = std::fs::read_to_string(&path).unwrap();
        // the format is the real one (16-bit/44.1), the old bitrate stays, the rest is untouched
        assert!(
            written.contains("tvg-desc=\"16-bit/44.1 kHz | ~900 kbps\""),
            "{written}"
        );
        assert!(written.contains("x-container=\"Ogg FLAC\""));
        assert!(written.contains("x-status=\"ok\""));
        assert!(written.contains("# my comment\n"));
        assert!(
            written.contains("#EXTINF:-1,Other\nhttp://127.0.0.1:1/none\n"),
            "unchecked stations are not touched"
        );

        // a second check changes nothing but the date, so on the same day nothing is written
        let station = playlist::parse_m3u(&written).unwrap().remove(0);
        let msg = run_check(vec![(1, station)], &path, &options, &tx).await;
        let Msg::Checked { saved, .. } = msg else {
            panic!()
        };
        assert_eq!(saved, Ok(false));
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn an_unreadable_playlist_is_reported_and_the_result_is_still_returned() {
        let url = station().await;
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let options = CheckOptions {
            measure: None,
            jobs: 1,
        };
        let station = Station {
            name: "T".into(),
            url,
            ..Station::default()
        };
        let missing = std::env::temp_dir().join("streamer-tui-no-such-dir/none.m3u");
        let Msg::Checked { ok, saved, .. } =
            run_check(vec![(1, station)], &missing, &options, &tx).await
        else {
            panic!("expected a result");
        };
        assert_eq!(ok, 1);
        assert!(saved.is_err());
    }
}
