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
use streamer_core::stream::RelayControl;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use app::{App, Command, Msg, Playing};

/// How long a search for renderers takes.
const SCAN_TIME: Duration = Duration::from_secs(4);
/// How long a frame of the spinner stays.
const SPINNER_EVERY: Duration = Duration::from_millis(100);
/// How long the saved renderer is waited for at its saved address, before searching for it.
const CONNECT_TIME: Duration = Duration::from_secs(3);

/// How many times the automatic start of the last station is tried, and how long to wait between
/// tries. A renderer that was asleep answers on the network a few seconds before its player is
/// ready, and the first try can find it in that window.
const AUTOSTART_TRIES: u32 = 3;
const AUTOSTART_RETRY_AFTER: Duration = Duration::from_secs(5);
/// A start by hand is tried again once, and only when the renderer took the stream and then
/// stayed stopped: that is what a renderer does that went back to sleep while the program ran.
/// Other failures (the station is down, the format is not played) are reported at once.
/// How long a station that is started while another plays may take to fill its buffer, with
/// what plays going on meanwhile.
const SWITCH_PREROLL: Duration = Duration::from_secs(15);
const MANUAL_TRIES: u32 = 2;
const MANUAL_RETRY_AFTER: Duration = Duration::from_secs(3);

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

    /// When a stream has to be converted here, wait for this many seconds of audio before
    /// starting, and keep up to four times as much; 0 turns the buffer off
    #[arg(long, default_value_t = 5, value_name = "SECONDS", value_parser = clap::value_parser!(u64).range(0..=60))]
    buffer: u64,

    /// Do not tell the renderer each new song of a converted stream. By default the stream is
    /// ended at a song change and the renderer is given the next song as its next track, so
    /// that it shows the song; a renderer that does not follow that stops at the change
    #[arg(long)]
    no_song_handoff: bool,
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
    let mut app = App::new(stations, args.device);
    if let Some(path) = &config_path {
        match streamer_core::config::Config::load(path) {
            Ok(config) => {
                app = app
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
    let options =
        PlayOptions::with_buffer_seconds(args.buffer).with_song_handoff(!args.no_song_handoff);
    let result = run(
        &mut terminal,
        app,
        &args.playlist,
        config_path.as_deref(),
        options,
    )
    .await;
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
    config: Option<&std::path::Path>,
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
    let mut spinner = tokio::time::interval(SPINNER_EVERY);
    spinner.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut pending = vec![app.first_command()];
    let mut autoplay: Option<tokio::task::JoinHandle<()>> = None;

    loop {
        // a station that went over by itself is shown now: the renderer is read again at once,
        // with its address known
        if std::mem::take(&mut app.refresh_wanted) {
            pending.push(Command::Refresh);
        }
        for command in pending.drain(..) {
            if command == Command::Refresh {
                if refreshing {
                    continue;
                }
                refreshing = true;
            }
            // an automatic start that is waiting to try again must not come back later and
            // replace what the user has started or stopped meanwhile
            if matches!(
                command,
                Command::Play(_) | Command::AutoPlay(_) | Command::Switch(_) | Command::Stop
            ) && let Some(task) = autoplay.take()
            {
                task.abort();
            }
            let is_auto = matches!(command, Command::AutoPlay(_) | Command::Switch(_));
            let task = spawn(command, &app, &stations, playlist, options, &msg_tx);
            if is_auto {
                autoplay = task;
            }
        }
        // the renderer in use is kept in the configuration file, so that the next start finds it
        // without a search
        if let Some(saved) = app.renderer_to_save()
            && let Some(path) = config
            && let Err(error) = streamer_core::config::save_renderer(path, &saved)
        {
            tracing::debug!(%error, "the configuration could not be written");
            app.error(format!("Could not save the renderer: {error}"));
        }
        if let Some(saved) = app.station_to_save()
            && let Some(path) = config
            && let Err(error) = streamer_core::config::save_station(path, &saved)
        {
            tracing::debug!(%error, "the configuration could not be written");
            app.error(format!("Could not save the station: {error}"));
        }
        // the buffer fills and drains all the time: its state is read again for every draw
        app.buffer = app.relay_control.as_ref().map(RelayControl::status);
        if let Some(incoming) = &mut app.incoming {
            incoming.buffer = incoming.control.as_ref().map(RelayControl::status);
        }
        app.track = app.relay_control.as_ref().and_then(RelayControl::track);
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
            // only while something loads: the screen is drawn again for the next frame
            _ = spinner.tick(), if app.is_loading() || app.buffer.is_some() || app.notice.is_some() || app.incoming.is_some() => app.tick_spinner(),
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
) -> Option<tokio::task::JoinHandle<()>> {
    let tx = tx.clone();
    if let Command::Check(selected) = command {
        let playlist = playlist.to_path_buf();
        tokio::spawn(async move {
            let _ = tx.send(run_check(selected, &playlist, &CheckOptions::default(), &tx).await);
        });
        return None;
    }
    if let Command::Connect(saved) = command {
        tokio::spawn(async move {
            let result = renderer::fetch_renderer(&saved.location, &saved.uuid, CONNECT_TIME)
                .await
                .map(Box::new)
                .map_err(|e| e.to_string());
            let _ = tx.send(Msg::Connected(result));
        });
        return None;
    }
    if command == Command::Scan {
        tokio::spawn(async move {
            let result = discover_renderers(SCAN_TIME, None)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(Msg::Scanned(result));
        });
        return None;
    }
    let renderer = app.active_renderer().cloned()?;
    let stations = Arc::clone(stations);
    let relay = app.relay.clone();
    let control = app.relay_control.clone();
    Some(tokio::spawn(async move {
        let msg = execute(
            command,
            renderer,
            &stations,
            Control {
                relay: relay.as_ref(),
                pause: control.as_ref(),
            },
            options,
            &tx,
        )
        .await;
        let _ = tx.send(msg);
    }))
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
    // a single station: the answer in words, for the status line
    let detail = match checked.as_slice() {
        [only] => Some(describe_check(only)),
        _ => None,
    };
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
        detail,
        saved,
    }
}

/// What a check of one station found, as a line: `Jazz FM: 24-bit/96 kHz, Ogg FLAC, song
/// information: yes (Thompson Twins – Hold Me Now)`.
fn describe_check(checked: &streamer_core::check::Checked) -> String {
    let name = &checked.station.name;
    match &checked.result {
        Err(error) => format!("{name}: {}", streamer_core::check::describe(error)),
        Ok(info) => {
            let mut parts = Vec::new();
            let quality = streamer_core::check::quality(info);
            if !quality.is_empty() {
                parts.push(quality);
            }
            parts.push(info.container.label().to_string());
            match info.names_songs() {
                Some(true) => {
                    let song = info
                        .track
                        .as_ref()
                        .and_then(streamer_core::stream::TrackInfo::headline)
                        .unwrap_or_default();
                    parts.push(format!("song information: yes ({song})"));
                }
                Some(false) => parts.push("song information: none".to_string()),
                // a kind of stream that is not looked at
                None => parts.push("song information: not checked for this kind".to_string()),
            }
            format!("{name}: {}", parts.join(", "))
        }
    }
}

/// What a command needs to know about a stream that goes through the relay of this program.
#[derive(Clone, Copy)]
struct Control<'a> {
    /// The relay's address and the address of the station behind it.
    relay: Option<&'a (String, String)>,
    /// Pauses and resumes the processing of the stream.
    pause: Option<&'a streamer_core::stream::RelayControl>,
}

/// Loads a station on the renderer and plays it.
async fn start_station(
    renderer: &Renderer,
    station: &Station,
    options: &PlayOptions,
    playing: Option<&streamer_core::stream::RelayControl>,
    events: &UnboundedSender<Msg>,
) -> Result<Msg, renderer::PlayError> {
    // a relay exists: its buffer is filling from now on, and is shown from now on
    let on_relay = |control| {
        let _ = events.send(Msg::Buffering(control));
    };
    let playback = match playing {
        // a station plays: the renderer goes over to the new one by itself
        Some(playing) => {
            renderer
                .switch_station_observed(station, options, playing, &on_relay)
                .await?
        }
        None => {
            renderer
                .play_station_observed(station, options, &on_relay)
                .await?
        }
    };
    let mut text = format!("Playing {}", station.name);
    if let Some(note) = playback.note() {
        text.push_str(&format!(" ({note})"));
    }
    Ok(Msg::Playing {
        text,
        playback,
        station_url: station.url.clone(),
    })
}

/// Runs `attempt` up to `tries` times, waiting `wait` after each failure that `retry_if` accepts
/// (`before_retry` is told of it first); the last error is returned when it is not retried or
/// every try has failed.
async fn retried<T, E, F, Fut>(
    tries: u32,
    wait: Duration,
    retry_if: impl Fn(&E) -> bool,
    mut before_retry: impl FnMut(u32, &E),
    mut attempt: F,
) -> Result<T, E>
where
    E: std::fmt::Display,
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, E>>,
{
    let mut done = 1;
    loop {
        match attempt().await {
            Ok(value) => return Ok(value),
            Err(error) if done < tries && retry_if(&error) => {
                tracing::debug!(attempt = done, %error, "tui: the start failed, trying again");
                before_retry(done, &error);
                tokio::time::sleep(wait).await;
                done += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

/// Whether a failed start looks like a renderer that was not ready: it took the stream and stayed
/// stopped.
fn renderer_stayed_stopped(error: &renderer::PlayError) -> bool {
    matches!(
        error,
        renderer::PlayError::Control(streamer_core::upnp::ControlError::DidNotStart)
    )
}

/// Tells the screen that a start is being tried again.
fn tell_retry(events: &UnboundedSender<Msg>, station: &Station) {
    let _ = events.send(Msg::Info(format!(
        "{} did not start: trying again (the renderer may have been asleep)",
        station.name
    )));
}

async fn execute(
    command: Command,
    renderer: Renderer,
    stations: &[Station],
    control: Control<'_>,
    options: PlayOptions,
    events: &UnboundedSender<Msg>,
) -> Msg {
    let Control { relay, pause } = control;
    let failed = |what: &str, e: &dyn std::fmt::Display| Msg::Failed(format!("{what}: {e}"));
    let transport = &renderer.transport;
    match command {
        Command::Play(station) => {
            let started = retried(
                MANUAL_TRIES,
                MANUAL_RETRY_AFTER,
                renderer_stayed_stopped,
                |_, _| tell_retry(events, &station),
                || start_station(&renderer, &station, &options, None, events),
            )
            .await;
            match started {
                Ok(msg) => msg,
                Err(e) => failed("Cannot start playback", &e),
            }
        }
        Command::Switch(station) => {
            let asked = std::time::Instant::now();
            tracing::debug!(station = %station.name, "tui: switch asked");
            // the buffer is filled before the renderer is told: only the first try waits for
            // it, a try after that is a renderer that stayed stopped, which has nothing to wait
            // for
            let first = std::sync::atomic::AtomicBool::new(true);
            let started = retried(
                MANUAL_TRIES,
                MANUAL_RETRY_AFTER,
                renderer_stayed_stopped,
                |_, _| tell_retry(events, &station),
                || {
                    // only the first try goes over from the station that plays; a try after it is
                    // a renderer that stayed stopped, and is given the address at once
                    let first = first.swap(false, std::sync::atomic::Ordering::SeqCst);
                    let options = if first {
                        options.with_preroll(Some(SWITCH_PREROLL))
                    } else {
                        options
                    };
                    let playing = pause.filter(|_| first);
                    let (renderer, station) = (&renderer, &station);
                    async move { start_station(renderer, station, &options, playing, events).await }
                },
            )
            .await;
            tracing::debug!(
                station = %station.name,
                ok = started.is_ok(),
                took = ?asked.elapsed(),
                "tui: switch finished"
            );
            match started {
                Ok(msg) => msg,
                // the renderer has not been told about it when the buffer did not fill: what
                // played goes on
                Err(e @ renderer::PlayError::Stream(_)) => Msg::SwitchFailed(format!(
                    "Cannot start {}: {e}. The station that was playing goes on",
                    station.name
                )),
                Err(e) => Msg::SwitchFailed(format!("Cannot start playback: {e}")),
            }
        }
        Command::AutoPlay(station) => {
            let started = retried(
                AUTOSTART_TRIES,
                AUTOSTART_RETRY_AFTER,
                |_| true,
                |_, _| tell_retry(events, &station),
                || start_station(&renderer, &station, &options, None, events),
            )
            .await;
            match started {
                Ok(msg) => msg,
                Err(e) => failed("Cannot start playback", &e),
            }
        }
        Command::Pause => match transport.pause().await {
            Ok(()) => {
                tracing::debug!(relayed = pause.is_some(), "tui: paused");
                // the renderer has stopped taking data: the relay stops reading the station too
                if let Some(relay_control) = pause {
                    relay_control.pause().await;
                }
                Msg::Done("Paused".to_string())
            }
            Err(e) => failed("Cannot pause", &e),
        },
        Command::Resume => {
            // a relayed stream carries on where it was; one sent directly has gone stale while
            // paused, so it is loaded again
            tracing::debug!(relayed = pause.is_some(), "tui: resume pressed");
            // the station behind the relay, from the playlist
            let station =
                relay.and_then(|(_, station_url)| stations.iter().find(|s| &s.url == station_url));
            let result = match pause {
                Some(relay_control) => {
                    renderer::resume_relayed(transport, stations, relay_control, station).await
                }
                None => renderer::resume(transport, stations).await,
            };
            tracing::debug!(ok = result.is_ok(), "tui: resume done");
            match result {
                Ok(()) => Msg::Done("Playing".to_string()),
                Err(e) => failed("Cannot start playback", &e),
            }
        }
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
            let result = read_state(&renderer, stations, relay).await;
            Msg::Status {
                uuid: renderer.uuid.clone(),
                result,
            }
        }
        // handled by `spawn`
        Command::Scan | Command::Connect(_) | Command::Check(_) => {
            Msg::Failed("unexpected command".to_string())
        }
    }
}

async fn read_state(
    renderer: &Renderer,
    stations: &[Station],
    relay: Option<&(String, String)>,
) -> Result<Playing, String> {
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
        .and_then(|uri| app::resolve_station(uri, relay, stations));
    tracing::debug!(
        uri = status.uri.as_deref().unwrap_or(""),
        relay = relay.map(|(url, _)| url.as_str()).unwrap_or(""),
        known = known.map(|s| s.name.as_str()).unwrap_or(""),
        "tui: the renderer was read"
    );
    // What the renderer says it plays. When it has learned no song from the stream, it says the
    // name of the station, as it was told: that is no song, and is left out. It is compared with
    // the name of every station of the playlist, because the station that is playing may not be
    // known yet (a moment after the start the renderer already says it).
    let is_a_station_name = |text: &str| {
        let text = text.trim();
        stations
            .iter()
            .any(|s| s.name.trim().eq_ignore_ascii_case(text))
    };
    let reported = streamer_core::stream::TrackInfo {
        artist: status.artist.clone().filter(|a| !is_a_station_name(a)),
        title: status.title.clone().filter(|t| !is_a_station_name(t)),
        album: status.album.clone().filter(|a| !is_a_station_name(a)),
        ..Default::default()
    }
    // a renderer may report quotation marks for what it does not know
    .cleaned();
    Ok(Playing {
        state: status.state,
        // the name of the station, or what the renderer says it plays (without the quotation
        // marks that a renderer may report for what it does not know)
        title: known.map(|s| s.name.clone()).or(status
            .title
            .as_deref()
            .and_then(streamer_core::stream::clean_value)),
        quality: known.and_then(|s| s.description.clone()),
        container: known.and_then(|s| s.container.clone()),
        station_url: known.map(|s| s.url.clone()),
        track: Some(reported).filter(|t| !t.is_empty()),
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

    /// [`super::execute`] for the tests that do not look at the messages sent meanwhile.
    async fn execute(
        command: Command,
        renderer: Renderer,
        stations: &[Station],
        control: Control<'_>,
        options: PlayOptions,
    ) -> Msg {
        let (events, _unused) = tokio::sync::mpsc::unbounded_channel();
        super::execute(command, renderer, stations, control, options, &events).await
    }

    /// A station that answers every request with an Ogg FLAC stream (16-bit/44.1 kHz).
    async fn station() -> String {
        station_serving(OGG_FLAC).await
    }

    /// A station that answers every request with this body.
    async fn station_serving(body: &'static [u8]) -> String {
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
                    let _ = socket.write_all(body).await;
                });
            }
        });
        format!("http://127.0.0.1:{port}/live")
    }

    /// A renderer whose transport answers like a Marantz that plays a relayed stream: the address
    /// it reports as playing is the relay's, not the station's.
    async fn renderer_playing(reported: &'static str) -> Renderer {
        fake_renderer(reported).await.0
    }

    /// Like [`renderer_playing`], and also the names of the actions it was asked to do.
    async fn fake_renderer(
        reported: &'static str,
    ) -> (Renderer, Arc<std::sync::Mutex<Vec<String>>>) {
        fake_renderer_saying(reported, "").await
    }

    /// A fake renderer that reports this metadata (DIDL-Lite) as what it plays.
    async fn fake_renderer_saying(
        reported: &'static str,
        playing_metadata: &'static str,
    ) -> (Renderer, Arc<std::sync::Mutex<Vec<String>>>) {
        let actions = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = Arc::clone(&actions);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let recorded = Arc::clone(&recorded);
                tokio::spawn(async move {
                    let mut data = Vec::new();
                    let mut buffer = [0u8; 4096];
                    // read the request: headers, then the body they announce
                    loop {
                        let n = socket.read(&mut buffer).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        data.extend_from_slice(&buffer[..n]);
                        let text = String::from_utf8_lossy(&data).to_string();
                        if let Some(end) = text.find("\r\n\r\n") {
                            let length = text[..end]
                                .lines()
                                .find_map(|l| {
                                    l.to_lowercase()
                                        .strip_prefix("content-length:")
                                        .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                                })
                                .unwrap_or(0);
                            if data.len() >= end + 4 + length {
                                break;
                            }
                        }
                    }
                    let request = String::from_utf8_lossy(&data).to_string();
                    let action = request
                        .lines()
                        .find(|l| l.to_lowercase().starts_with("soapaction:"))
                        .and_then(|l| l.split('#').nth(1))
                        .map(|a| a.trim().trim_end_matches('"').to_string())
                        .unwrap_or_default();
                    recorded.lock().unwrap().push(action);
                    // the metadata that it was given with the address, as text
                    if let (Some(a), Some(b)) = (
                        request.find("<CurrentURIMetaData>"),
                        request.find("</CurrentURIMetaData>"),
                    ) {
                        let text = &request[a + "<CurrentURIMetaData>".len()..b];
                        let text = text
                            .replace("&lt;", "<")
                            .replace("&gt;", ">")
                            .replace("&quot;", "\"")
                            .replace("&apos;", "'")
                            .replace("&amp;", "&");
                        recorded.lock().unwrap().push(format!("meta={text}"));
                    }
                    if let Some(start) = request.find("<CurrentURI>") {
                        let rest = &request[start + "<CurrentURI>".len()..];
                        if let Some(end) = rest.find("</CurrentURI>") {
                            recorded
                                .lock()
                                .unwrap()
                                .push(format!("uri={}", &rest[..end]));
                        }
                    }
                    let inner = if request.contains("GetProtocolInfo") {
                        // like the Marantz: plain FLAC, no Ogg
                        "<Source></Source><Sink>http-get:*:audio/flac:*,http-get:*:audio/mpeg:*</Sink>".to_string()
                    } else if request.contains("GetTransportInfo") {
                        "<CurrentTransportState>PLAYING</CurrentTransportState>".to_string()
                    } else {
                        format!(
                            "<TrackURI>{reported}</TrackURI><TrackMetaData>{playing_metadata}</TrackMetaData><RelTime>0:00:10</RelTime><TrackDuration>NOT_IMPLEMENTED</TrackDuration>"
                        )
                    };
                    let body = format!(
                        "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><u:R xmlns:u=\"x\">{inner}</u:R></s:Body></s:Envelope>"
                    );
                    let reply = format!(
                        "HTTP/1.0 200 OK\r\ncontent-type: text/xml\r\ncontent-length: {}\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = socket.write_all(reply.as_bytes()).await;
                });
            }
        });
        let service = streamer_core::upnp::Service {
            service_type: "urn:schemas-upnp-org:service:AVTransport:1".to_string(),
            kind: streamer_core::upnp::ServiceKind::AVTransport,
            version: 1,
            service_id: String::new(),
            scpd_url: format!("http://127.0.0.1:{port}/scpd"),
            control_url: format!("http://127.0.0.1:{port}/ctl"),
            event_sub_url: None,
        };
        let connection_service = streamer_core::upnp::Service {
            service_type: "urn:schemas-upnp-org:service:ConnectionManager:1".to_string(),
            kind: streamer_core::upnp::ServiceKind::ConnectionManager,
            ..service.clone()
        };
        let renderer = Renderer {
            name: "Fake".to_string(),
            model: None,
            uuid: "fake".to_string(),
            address: "127.0.0.1".to_string(),
            location: "http://127.0.0.1/desc.xml".to_string(),
            transport: streamer_core::upnp::AvTransport::new(&service, "127.0.0.1").unwrap(),
            volume: None,
            connection: streamer_core::upnp::ConnectionManager::new(
                &connection_service,
                "127.0.0.1",
            )
            .ok(),
        };
        (renderer, actions)
    }

    /// A relay of this program, for its control. Nothing is fetched until a renderer asks.
    async fn some_relay() -> streamer_core::stream::Relay {
        streamer_core::stream::Relay::start_with(
            "http://127.0.0.1:1/live",
            streamer_core::stream::Conversion::OggFlacToFlac,
            "audio/flac",
            "127.0.0.1".parse().unwrap(),
            // no start delay: nothing connects to this relay, so nothing could fill a buffer
            Some(streamer_core::stream::BufferConfig::from_prefill_seconds(0)),
        )
        .await
        .unwrap()
    }

    fn controls<'a>(pause: Option<&'a streamer_core::stream::RelayControl>) -> Control<'a> {
        Control { relay: None, pause }
    }

    #[tokio::test]
    async fn pausing_a_relayed_stream_pauses_the_renderer_and_the_relay() {
        let (renderer, actions) = fake_renderer("http://127.0.0.1:1/x.flac").await;
        let relay = some_relay().await;
        let control = relay.control().unwrap();
        let msg = execute(
            Command::Pause,
            renderer,
            &playlist_stations(),
            controls(Some(&control)),
            PlayOptions::default(),
        )
        .await;
        assert!(matches!(&msg, Msg::Done(text) if text == "Paused"));
        assert!(control.is_paused(), "the relay stops processing too");
        assert_eq!(*actions.lock().unwrap(), ["Pause"]);
    }

    #[tokio::test]
    async fn resuming_starts_the_stream_again_and_the_relay_works_again() {
        // a live stream cannot go on from where it was paused: the renderer loads it again
        let (renderer, actions) = fake_renderer("http://127.0.0.1:1/x.flac").await;
        let relay = some_relay().await;
        let control = relay.control().unwrap();
        control.pause().await;
        let msg = execute(
            Command::Resume,
            renderer,
            &playlist_stations(),
            controls(Some(&control)),
            PlayOptions::default(),
        )
        .await;
        assert!(
            matches!(&msg, Msg::Done(text) if text == "Playing"),
            "{msg:?}"
        );
        assert!(!control.is_paused(), "the relay processes the stream again");
        let actions = actions.lock().unwrap();
        assert!(
            actions.contains(&"SetAVTransportURI".to_string()),
            "{actions:?}"
        );
        assert!(actions.contains(&"Play".to_string()));
    }

    fn relayed_controls<'a>(
        pause: &'a streamer_core::stream::RelayControl,
        relay: &'a (String, String),
    ) -> Control<'a> {
        Control {
            relay: Some(relay),
            pause: Some(pause),
        }
    }

    #[tokio::test]
    async fn a_relayed_stream_is_resumed_by_stopping_and_loading_a_fresh_address_of_the_relay() {
        let (renderer, actions) = fake_renderer("http://192.168.0.121:44575/token.flac").await;
        let relay = some_relay().await;
        let control = relay.control().unwrap();
        control.pause().await;
        let mapping = (
            "http://192.168.0.121:44575/token.flac".to_string(),
            "http://example.org/rock".to_string(),
        );
        let msg = execute(
            Command::Resume,
            renderer,
            &playlist_stations(),
            relayed_controls(&control, &mapping),
            PlayOptions::default(),
        )
        .await;
        assert!(
            matches!(&msg, Msg::Done(text) if text == "Playing"),
            "{msg:?}"
        );
        assert!(
            !control.is_paused(),
            "the relay connects to the station again"
        );
        let actions = actions.lock().unwrap();
        let position = |name: &str| actions.iter().position(|a| a == name);
        // stopped first, then the stream is loaded, then played: a fresh start, with no resume
        // from pause
        let (stop, load, play) = (
            position("Stop"),
            position("SetAVTransportURI"),
            position("Play"),
        );
        assert!(stop < load && load < play, "{actions:?}");
        // and the address is not the one the renderer already has: a speaker that is paused with
        // an address, and is told to load that same address, may take it for the stream it has
        let loaded = actions.iter().find_map(|a| a.strip_prefix("uri=")).unwrap();
        assert_eq!(loaded, format!("{}?start=1", relay.url()));
        assert_ne!(loaded, "http://192.168.0.121:44575/token.flac");
    }

    #[tokio::test]
    async fn every_resume_loads_another_address() {
        let relay = some_relay().await;
        let control = relay.control().unwrap();
        let mapping = (
            relay.url().to_string(),
            "http://example.org/rock".to_string(),
        );
        let mut loaded = Vec::new();
        for _ in 0..3 {
            let (renderer, actions) = fake_renderer("http://127.0.0.1:1/x.flac").await;
            control.pause().await;
            execute(
                Command::Resume,
                renderer,
                &playlist_stations(),
                relayed_controls(&control, &mapping),
                PlayOptions::default(),
            )
            .await;
            loaded.extend(
                actions
                    .lock()
                    .unwrap()
                    .iter()
                    .filter_map(|a| a.strip_prefix("uri="))
                    .map(str::to_string),
            );
        }
        assert_eq!(
            loaded,
            [1, 2, 3].map(|n| format!("{}?start={n}", relay.url()))
        );
    }

    #[tokio::test]
    async fn a_stream_that_is_not_in_the_playlist_is_reloaded_from_what_the_renderer_has() {
        // the relay's mapping names a station that is not in the list: no title to load it with
        let (renderer, actions) = fake_renderer("http://192.168.0.121:44575/token.flac").await;
        let relay = some_relay().await;
        let control = relay.control().unwrap();
        let mapping = (
            "http://192.168.0.121:44575/token.flac".to_string(),
            "http://example.org/not-in-the-list".to_string(),
        );
        let msg = execute(
            Command::Resume,
            renderer,
            &playlist_stations(),
            relayed_controls(&control, &mapping),
            PlayOptions::default(),
        )
        .await;
        assert!(matches!(msg, Msg::Done(_)));
        assert!(
            actions
                .lock()
                .unwrap()
                .contains(&"SetAVTransportURI".to_string())
        );
    }

    #[tokio::test]
    async fn a_start_that_works_the_first_time_is_not_repeated() {
        let tries = std::sync::atomic::AtomicU32::new(0);
        let started = std::time::Instant::now();
        let result: Result<&str, String> = super::retried(
            3,
            Duration::from_millis(300),
            |_: &String| true,
            |_, _| {},
            || {
                tries.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                async { Ok("playing") }
            },
        )
        .await;
        assert_eq!(result, Ok("playing"));
        assert_eq!(tries.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(
            started.elapsed() < Duration::from_millis(200),
            "no waiting after a success"
        );
    }

    #[tokio::test]
    async fn a_start_that_fails_is_tried_again_after_a_wait_until_it_works() {
        // the renderer was asleep: the first two tries fail, the third works
        let tries = std::sync::atomic::AtomicU32::new(0);
        let started = std::time::Instant::now();
        let result: Result<u32, String> = super::retried(
            3,
            Duration::from_millis(60),
            |_: &String| true,
            |_, _| {},
            || {
                let n = tries.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                async move {
                    if n < 3 {
                        Err(format!("not ready ({n})"))
                    } else {
                        Ok(n)
                    }
                }
            },
        )
        .await;
        assert_eq!(result, Ok(3));
        assert!(
            started.elapsed() >= Duration::from_millis(120),
            "it waited after each of the two failures: {:?}",
            started.elapsed()
        );
    }

    #[tokio::test]
    async fn a_start_that_never_works_gives_up_after_the_tries_with_the_last_error() {
        let tries = std::sync::atomic::AtomicU32::new(0);
        let result: Result<(), String> = super::retried(
            3,
            Duration::from_millis(5),
            |_: &String| true,
            |_, _| {},
            || {
                let n = tries.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                async move { Err(format!("failure {n}")) }
            },
        )
        .await;
        assert_eq!(result, Err("failure 3".to_string()));
        assert_eq!(tries.load(std::sync::atomic::Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn only_the_failures_that_are_accepted_are_tried_again_and_each_retry_is_announced() {
        // a failure that is not "stayed stopped" (the station is down, say) is reported at once
        let tries = std::sync::atomic::AtomicU32::new(0);
        let told = std::sync::atomic::AtomicU32::new(0);
        let result: Result<(), String> = super::retried(
            2,
            Duration::from_millis(5),
            |e: &String| e == "stayed stopped",
            |_, _| {
                told.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            },
            || {
                tries.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                async { Err("the station is down".to_string()) }
            },
        )
        .await;
        assert_eq!(result, Err("the station is down".to_string()));
        assert_eq!(
            tries.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "not repeated"
        );
        assert_eq!(told.load(std::sync::atomic::Ordering::SeqCst), 0);

        // one that is accepted is tried again once, and the screen is told before the wait
        let tries = std::sync::atomic::AtomicU32::new(0);
        let told = std::sync::atomic::AtomicU32::new(0);
        let result: Result<u32, String> = super::retried(
            2,
            Duration::from_millis(5),
            |e: &String| e == "stayed stopped",
            |_, _| {
                told.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            },
            || {
                let n = tries.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                async move {
                    if n == 1 {
                        Err("stayed stopped".to_string())
                    } else {
                        Ok(n)
                    }
                }
            },
        )
        .await;
        assert_eq!(result, Ok(2));
        assert_eq!(told.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn only_a_renderer_that_took_the_stream_and_stayed_stopped_counts_as_not_ready() {
        use streamer_core::upnp::ControlError;
        assert!(super::renderer_stayed_stopped(
            &renderer::PlayError::Control(ControlError::DidNotStart)
        ));
        assert!(!super::renderer_stayed_stopped(
            &renderer::PlayError::Unsupported("no".to_string())
        ));
        assert!(!super::renderer_stayed_stopped(
            &renderer::PlayError::Stream(streamer_core::stream::StreamError::Timeout)
        ));
    }

    #[tokio::test]
    async fn an_automatic_start_plays_like_a_manual_one() {
        let (renderer, actions) = fake_renderer("http://127.0.0.1:1/x.flac").await;
        let (events, _received) = tokio::sync::mpsc::unbounded_channel();
        let msg = super::execute(
            Command::AutoPlay(station_of("Ogg FLAC")),
            renderer,
            &[],
            Control {
                relay: None,
                pause: None,
            },
            PlayOptions::with_buffer_seconds(1),
            &events,
        )
        .await;
        assert!(matches!(msg, Msg::Playing { .. }), "{msg:?}");
        let actions = actions.lock().unwrap();
        assert_eq!(
            actions
                .iter()
                .filter(|a| a.as_str() == "SetAVTransportURI")
                .count(),
            1,
            "loaded once: a start that works is not repeated"
        );
    }

    /// A station for the Play tests: where it is, and what it is.
    fn station_of(container: &str) -> Station {
        Station {
            name: "Jazz FM".to_string(),
            // nothing listens here: the relay's early attempt fails quietly, which is all the
            // tests need
            url: "http://127.0.0.1:1/live".to_string(),
            container: Some(container.to_string()),
            ..Station::default()
        }
    }

    #[tokio::test]
    async fn a_relayed_station_tells_about_its_buffer_the_moment_the_relay_exists() {
        // the renderer plays plain FLAC only, and the station is Ogg FLAC: a relay is needed
        let (renderer, _) = fake_renderer("http://127.0.0.1:1/x.flac").await;
        let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
        let msg = super::execute(
            Command::Play(station_of("Ogg FLAC")),
            renderer,
            &[],
            Control {
                relay: None,
                pause: None,
            },
            PlayOptions::with_buffer_seconds(1),
            &events,
        )
        .await;
        assert!(matches!(msg, Msg::Playing { .. }), "{msg:?}");

        // the buffer was announced while the stream was starting, before the result
        let Ok(Msg::Buffering(control)) = received.try_recv() else {
            panic!("the buffer was not announced");
        };
        assert_eq!(control.status().target, std::time::Duration::from_secs(1));
        assert!(received.try_recv().is_err(), "once");
    }

    #[tokio::test]
    async fn a_station_that_cannot_be_reached_does_not_touch_the_renderer_that_plays() {
        let (renderer, actions) = fake_renderer("http://127.0.0.1:1/x.flac").await;
        let (events, _received) = tokio::sync::mpsc::unbounded_channel();
        let msg = super::execute(
            Command::Switch(station_of("Ogg FLAC")),
            renderer,
            &[],
            Control {
                relay: None,
                pause: None,
            },
            PlayOptions::with_buffer_seconds(1),
            &events,
        )
        .await;
        assert!(
            matches!(&msg, Msg::SwitchFailed(text) if text.contains("goes on")),
            "{msg:?}"
        );
        assert!(
            !actions
                .lock()
                .unwrap()
                .iter()
                .any(|a| a == "SetAVTransportURI"),
            "the renderer was not told about the station"
        );
    }

    #[tokio::test]
    async fn the_renderer_is_told_the_song_along_with_the_station_when_a_stream_starts() {
        // a station that says what the song is, and a renderer that needs the stream converted
        let songs: &'static [u8] = include_bytes!("../../core/tests/fixtures/flac/songs.oga");
        let url = station_serving(songs).await;
        let (renderer, actions) = fake_renderer("http://127.0.0.1:1/x.flac").await;
        let (events, _received) = tokio::sync::mpsc::unbounded_channel();
        let station = Station {
            name: "Radio Calico".to_string(),
            url,
            container: Some("Ogg FLAC".to_string()),
            ..Station::default()
        };
        let msg = super::execute(
            Command::Play(station),
            renderer,
            &[],
            Control {
                relay: None,
                pause: None,
            },
            PlayOptions::with_buffer_seconds(1),
            &events,
        )
        .await;
        assert!(matches!(msg, Msg::Playing { .. }), "{msg:?}");
        let actions = actions.lock().unwrap();
        let meta = actions
            .iter()
            .find_map(|a| a.strip_prefix("meta="))
            .expect("metadata was sent");
        // the song that the station announced, and the station
        let doc = roxmltree::Document::parse(meta).expect("well formed");
        let text = |name: &str| {
            doc.descendants()
                .find(|n| n.is_element() && n.tag_name().name() == name)
                .and_then(|n| n.text())
                .map(str::to_string)
        };
        // the relay had both songs at once; the first is what plays first, but the one the
        // station announced last is the live edge: either way it is a real song, not the station
        let title = text("title").unwrap();
        assert!(
            title == "Hold Me Now" || title == "Three Days Grace - Break",
            "title was {title:?}"
        );
        assert_ne!(title, "Radio Calico");
    }

    #[tokio::test]
    async fn a_stream_that_says_nothing_about_its_songs_is_told_as_the_station() {
        let url = station().await; // only an encoder tag
        let (renderer, actions) = fake_renderer("http://127.0.0.1:1/x.flac").await;
        let (events, _received) = tokio::sync::mpsc::unbounded_channel();
        let station = Station {
            name: "Radio Calico".to_string(),
            url,
            container: Some("Ogg FLAC".to_string()),
            ..Station::default()
        };
        let started = std::time::Instant::now();
        super::execute(
            Command::Play(station),
            renderer,
            &[],
            Control {
                relay: None,
                pause: None,
            },
            PlayOptions::with_buffer_seconds(1),
            &events,
        )
        .await;
        // the wait for a song is short: it does not hold the start back for long
        assert!(
            started.elapsed() < std::time::Duration::from_secs(4),
            "{:?}",
            started.elapsed()
        );
        let actions = actions.lock().unwrap();
        let meta = actions
            .iter()
            .find_map(|a| a.strip_prefix("meta="))
            .unwrap();
        assert!(meta.contains("<dc:title>Radio Calico</dc:title>"), "{meta}");
        assert!(!meta.contains("upnp:artist"));
    }

    #[tokio::test]
    async fn the_song_that_a_renderer_reports_for_a_direct_stream_is_picked_up() {
        // the renderer read the song from the stream itself and reports it
        let didl = "&lt;DIDL-Lite xmlns=&quot;urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/&quot; xmlns:dc=&quot;http://purl.org/dc/elements/1.1/&quot; xmlns:upnp=&quot;urn:schemas-upnp-org:metadata-1-0/upnp/&quot;&gt;&lt;item id=&quot;0&quot; parentID=&quot;-1&quot; restricted=&quot;1&quot;&gt;&lt;dc:title&gt;Hold Me Now&lt;/dc:title&gt;&lt;upnp:artist&gt;Thompson Twins&lt;/upnp:artist&gt;&lt;upnp:album&gt;Greatest Hits&lt;/upnp:album&gt;&lt;upnp:class&gt;object.item.audioItem&lt;/upnp:class&gt;&lt;/item&gt;&lt;/DIDL-Lite&gt;";
        let (renderer, _) = fake_renderer_saying("http://example.org/jazz", didl).await;
        let playing = read_state(&renderer, &playlist_stations(), None)
            .await
            .unwrap();
        let track = playing.track.expect("the reported song");
        assert_eq!(
            track.headline().as_deref(),
            Some("Thompson Twins – Hold Me Now")
        );
        assert_eq!(track.album.as_deref(), Some("Greatest Hits"));
    }

    #[tokio::test]
    async fn quotation_marks_that_a_renderer_reports_for_what_it_does_not_know_are_nothing() {
        // empty tags sent as "" by a station, and passed on by the renderer
        let didl = "&lt;DIDL-Lite xmlns=&quot;urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/&quot; xmlns:dc=&quot;http://purl.org/dc/elements/1.1/&quot; xmlns:upnp=&quot;urn:schemas-upnp-org:metadata-1-0/upnp/&quot;&gt;&lt;item id=&quot;0&quot; parentID=&quot;-1&quot; restricted=&quot;1&quot;&gt;&lt;dc:title&gt;&quot;&quot;&lt;/dc:title&gt;&lt;upnp:artist&gt;&quot;&quot;&lt;/upnp:artist&gt;&lt;upnp:album&gt;&quot;&quot;&lt;/upnp:album&gt;&lt;upnp:class&gt;object.item.audioItem&lt;/upnp:class&gt;&lt;/item&gt;&lt;/DIDL-Lite&gt;";
        // a station the playlist does not know, so that the title would be the renderer's
        let (renderer, _) = fake_renderer_saying("http://elsewhere.example/x", didl).await;
        let playing = read_state(&renderer, &playlist_stations(), None)
            .await
            .unwrap();
        assert_eq!(
            playing.track, None,
            "no song, not a song of two quotation marks"
        );
        assert_eq!(playing.title, None, "and no title of two quotation marks");
    }

    /// DIDL-Lite, escaped for the answer of the fake renderer, with these fields.
    fn didl_saying(fields: &str) -> &'static str {
        let didl = format!(
            "<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\"><item id=\"0\" parentID=\"-1\" restricted=\"1\">{fields}<upnp:class>object.item.audioItem</upnp:class></item></DIDL-Lite>"
        );
        let escaped = didl
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;");
        Box::leak(escaped.into_boxed_str())
    }

    #[tokio::test]
    async fn the_station_name_echoed_by_the_renderer_is_no_song_even_before_the_station_is_known() {
        // the moment after a start: the renderer says the name of the station it was told, and
        // the address it plays is not matched to a station yet, so nothing says which one it is
        let didl = didl_saying("<dc:title>Rock FM</dc:title>");
        let (renderer, _) =
            fake_renderer_saying("http://192.168.0.121:1/not-matched-yet.flac", didl).await;
        let playing = read_state(&renderer, &playlist_stations(), None)
            .await
            .unwrap();
        assert_eq!(playing.station_url, None, "not matched");
        assert_eq!(playing.track, None, "and still not shown as a song");
    }

    #[tokio::test]
    async fn the_name_of_any_station_is_left_out_whatever_its_case_and_spaces() {
        for echoed in ["Rock FM", "rock fm", "  ROCK FM ", "Jazz FM"] {
            let didl = didl_saying(&format!(
                "<dc:title>{echoed}</dc:title><upnp:album>{echoed}</upnp:album>"
            ));
            let (renderer, _) = fake_renderer_saying("http://elsewhere.example/x", didl).await;
            let playing = read_state(&renderer, &playlist_stations(), None)
                .await
                .unwrap();
            assert_eq!(playing.track, None, "{echoed:?}");
        }
    }

    #[tokio::test]
    async fn a_real_song_keeps_its_title_and_artist_and_loses_the_station_name_as_album() {
        // we told the renderer the station as the album, because the station gave no album
        let didl = didl_saying(
            "<dc:title>Hold Me Now</dc:title><upnp:artist>Thompson Twins</upnp:artist><upnp:album>Rock FM</upnp:album>",
        );
        let (renderer, _) = fake_renderer_saying("http://elsewhere.example/x", didl).await;
        let playing = read_state(&renderer, &playlist_stations(), None)
            .await
            .unwrap();
        let track = playing.track.expect("the song");
        assert_eq!(
            track.headline().as_deref(),
            Some("Thompson Twins – Hold Me Now")
        );
        assert_eq!(track.album, None, "the station's name is not an album");
        assert_eq!(track.details(), None);
    }

    #[tokio::test]
    async fn the_name_of_the_station_that_a_renderer_reports_is_not_taken_for_a_song() {
        // we told the renderer the station's name as the title: that is no song
        let didl = "&lt;DIDL-Lite xmlns=&quot;urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/&quot; xmlns:dc=&quot;http://purl.org/dc/elements/1.1/&quot; xmlns:upnp=&quot;urn:schemas-upnp-org:metadata-1-0/upnp/&quot;&gt;&lt;item id=&quot;0&quot; parentID=&quot;-1&quot; restricted=&quot;1&quot;&gt;&lt;dc:title&gt;Jazz FM&lt;/dc:title&gt;&lt;upnp:class&gt;object.item.audioItem&lt;/upnp:class&gt;&lt;/item&gt;&lt;/DIDL-Lite&gt;";
        let (renderer, _) = fake_renderer_saying("http://example.org/jazz", didl).await;
        let playing = read_state(&renderer, &playlist_stations(), None)
            .await
            .unwrap();
        assert_eq!(playing.track, None);
    }

    #[tokio::test]
    async fn a_station_sent_directly_has_no_buffer_to_announce() {
        // plain FLAC goes straight to a renderer that plays plain FLAC
        let (renderer, _) = fake_renderer("http://127.0.0.1:1/x.flac").await;
        let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
        let msg = super::execute(
            Command::Play(station_of("FLAC")),
            renderer,
            &[],
            Control {
                relay: None,
                pause: None,
            },
            PlayOptions::with_buffer_seconds(1),
            &events,
        )
        .await;
        let Msg::Playing { playback, .. } = msg else {
            panic!("expected playing");
        };
        assert!(!playback.is_relayed());
        assert!(received.try_recv().is_err(), "no relay, so no buffer");
    }

    #[tokio::test]
    async fn resuming_a_direct_stream_still_loads_it_again() {
        // a stream that goes straight to the renderer has gone stale while paused
        let (renderer, actions) = fake_renderer("http://example.org/jazz").await;
        let msg = execute(
            Command::Resume,
            renderer,
            &playlist_stations(),
            controls(None),
            PlayOptions::default(),
        )
        .await;
        assert!(matches!(msg, Msg::Done(_)), "{msg:?}");
        assert!(
            actions
                .lock()
                .unwrap()
                .contains(&"SetAVTransportURI".to_string())
        );
    }

    #[tokio::test]
    async fn pausing_a_direct_stream_only_pauses_the_renderer() {
        let (renderer, actions) = fake_renderer("http://example.org/jazz").await;
        let msg = execute(
            Command::Pause,
            renderer,
            &playlist_stations(),
            controls(None),
            PlayOptions::default(),
        )
        .await;
        assert!(matches!(msg, Msg::Done(_)));
        assert_eq!(*actions.lock().unwrap(), ["Pause"]);
    }

    fn playlist_stations() -> Vec<Station> {
        vec![
            Station {
                name: "Jazz FM".into(),
                url: "http://example.org/jazz".into(),
                description: Some("16-bit/44.1 kHz | ~900 kbps".into()),
                container: Some("Ogg FLAC".into()),
                ..Station::default()
            },
            Station {
                name: "Rock FM".into(),
                url: "http://example.org/rock".into(),
                ..Station::default()
            },
        ]
    }

    #[tokio::test]
    async fn the_state_of_a_relayed_station_says_which_station_it_is() {
        let relay_url = "http://192.168.0.121:44575/token.flac";
        let renderer = renderer_playing(relay_url).await;
        let stations = playlist_stations();
        let relay = (relay_url.to_string(), "http://example.org/rock".to_string());

        let playing = read_state(&renderer, &stations, Some(&relay))
            .await
            .unwrap();
        assert_eq!(playing.state, "PLAYING");
        assert_eq!(
            playing.uri.as_deref(),
            Some(relay_url),
            "what the renderer says"
        );
        assert_eq!(
            playing.station_url.as_deref(),
            Some("http://example.org/rock")
        );
        assert_eq!(playing.title.as_deref(), Some("Rock FM"));
    }

    #[tokio::test]
    async fn without_the_relay_the_station_behind_it_cannot_be_known() {
        // for instance a stream that another program started
        let renderer = renderer_playing("http://192.168.0.121:44575/token.flac").await;
        let playing = read_state(&renderer, &playlist_stations(), None)
            .await
            .unwrap();
        assert_eq!(playing.station_url, None);
    }

    #[tokio::test]
    async fn a_station_sent_directly_is_known_by_its_own_address() {
        let renderer = renderer_playing("http://example.org/jazz").await;
        let playing = read_state(&renderer, &playlist_stations(), None)
            .await
            .unwrap();
        assert_eq!(
            playing.station_url.as_deref(),
            Some("http://example.org/jazz")
        );
        assert_eq!(
            playing.quality.as_deref(),
            Some("16-bit/44.1 kHz | ~900 kbps")
        );
        assert_eq!(playing.container.as_deref(), Some("Ogg FLAC"));
    }

    /// The whole way: the renderer reports the relay's address, the message that started the
    /// playback gives the app the relay's address, and the list row ends up green.
    #[tokio::test]
    async fn a_relayed_station_ends_up_green_in_the_list() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;
        use ratatui::style::Color;

        let relay_url = "http://192.168.0.121:44575/token.flac";
        let renderer = renderer_playing(relay_url).await;
        let stations = playlist_stations();
        let mut app = App::new(stations.clone(), None);
        // what `Msg::Playing` does to the app, without a real relay
        app.relay = Some((relay_url.to_string(), "http://example.org/rock".to_string()));
        let playing = read_state(&renderer, &stations, app.relay.as_ref())
            .await
            .unwrap();
        app.on_msg(Msg::Status {
            uuid: "fake".into(),
            result: Ok(playing),
        });
        // the fake renderer must be the active one for its answer to count
        app.renderers = vec![renderer];
        app.active = Some(0);
        let playing = read_state(&app.renderers[0], &stations, app.relay.as_ref())
            .await
            .unwrap();
        app.on_msg(Msg::Status {
            uuid: "fake".into(),
            result: Ok(playing),
        });
        assert_eq!(
            app.playing.as_ref().and_then(|p| p.station_url.as_deref()),
            Some("http://example.org/rock")
        );

        let mut terminal = Terminal::new(TestBackend::new(100, 16)).unwrap();
        terminal.draw(|frame| ui::draw(frame, &mut app)).unwrap();
        let cells = terminal.backend().buffer().clone();
        let mut colours = Vec::new();
        for y in 6..16 {
            let line: String = (0..100)
                .map(|x| cells[(x, y)].symbol().to_string())
                .collect();
            for name in ["Jazz FM", "Rock FM"] {
                if let Some(at) = line.find(name) {
                    colours.push((name, cells[(at as u16, y)].fg));
                }
            }
        }
        assert!(colours.contains(&("Rock FM", Color::Green)), "{colours:?}");
        // the selected row (Jazz FM) is the white bar with black text
        assert!(colours.contains(&("Jazz FM", Color::Black)), "{colours:?}");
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
            detail,
        } = msg
        else {
            panic!("expected a result");
        };
        assert_eq!((ok, failed, saved), (1, 0, Ok(true)));
        // a single station: the answer in words (this fixture has an encoder tag only)
        let detail = detail.expect("one station: a detail");
        assert!(detail.contains("16-bit/44.1 kHz, Ogg FLAC"), "{detail}");
        assert!(detail.contains("song information: none"), "{detail}");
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

    /// Checks one station of a playlist file, and returns the answer and the file afterwards.
    async fn check_one(body: &'static [u8]) -> (Msg, String) {
        let url = station_serving(body).await;
        let original = format!("#EXTM3U\n#EXTINF:-1,Test Radio\n{url}\n");
        let path = temporary_playlist(&original);
        let station = playlist::parse_m3u(&original).unwrap().remove(0);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let options = CheckOptions {
            measure: None,
            jobs: 1,
        };
        let msg = run_check(vec![(1, station)], &path, &options, &tx).await;
        let written = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        (msg, written)
    }

    fn detail_of(msg: Msg) -> String {
        match msg {
            Msg::Checked { detail, .. } => detail.expect("a detail"),
            other => panic!("expected a result, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_check_says_whether_the_stream_names_its_songs_and_what_one_is() {
        let songs: &'static [u8] = include_bytes!("../../core/tests/fixtures/flac/songs.oga");
        let (msg, written) = check_one(songs).await;
        let detail = detail_of(msg);
        assert!(
            detail.contains("song information: yes (Three Days Grace - Break)"),
            "{detail}"
        );
        assert!(detail.starts_with("Test Radio: "));
        // and the playlist keeps the answer, a plain yes
        assert!(written.contains("x-track-info=\"yes\""), "{written}");
        assert!(
            !written.contains("Three Days Grace"),
            "an example would be out of date soon"
        );
    }

    #[tokio::test]
    async fn a_check_of_a_stream_without_songs_says_none_and_records_no() {
        let (msg, written) = check_one(OGG_FLAC).await;
        assert!(detail_of(msg).contains("song information: none"));
        assert!(written.contains("x-track-info=\"no\""), "{written}");
    }

    #[tokio::test]
    async fn a_kind_of_stream_that_is_not_looked_at_records_nothing_about_songs() {
        let plain: &'static [u8] = include_bytes!("../../core/tests/fixtures/flac/tone440.flac");
        let (msg, written) = check_one(plain).await;
        assert!(detail_of(msg).contains("not checked for this kind"));
        assert!(!written.contains("x-track-info"), "{written}");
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
