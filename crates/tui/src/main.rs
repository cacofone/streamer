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
use streamer_core::renderer::{self, Renderer, discover_renderers};
use streamer_core::session::{HandoffMode, PcmOptions, PcmSession};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use app::{App, Command, Msg, Playing};

/// How long a search for renderers takes.
const SCAN_TIME: Duration = Duration::from_secs(4);
/// How long a frame of the spinner stays.
const SPINNER_EVERY: Duration = Duration::from_millis(100);
/// How often the screen is drawn again for a buffer meter and a song, when nothing else moves.
const METERS_EVERY: Duration = Duration::from_millis(500);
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
    /// Marantz keeps showing the format), `fresh` starts the new station on the renderer at a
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
    let options = PcmOptions {
        prefill: Duration::from_secs(args.buffer),
        handoff: args.handoff.into(),
        direct: !args.no_direct,
        ..PcmOptions::default()
    };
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
    options: PcmOptions,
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
    let mut meters = tokio::time::interval(METERS_EVERY);
    meters.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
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
                Command::Play(_)
                    | Command::AutoPlay(_)
                    | Command::Switch(_)
                    | Command::CancelSwitch
                    | Command::Stop
            ) && let Some(task) = autoplay.take()
            {
                task.abort();
            }
            if command == Command::CancelSwitch {
                continue;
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
        app.buffer = app
            .session
            .as_ref()
            .map(|session| session.status())
            .or_else(|| app.loading.as_ref().map(|live| live.status()));
        if let Some(incoming) = &mut app.incoming {
            incoming.buffer = incoming.live.as_ref().map(|live| live.status());
        }
        // While a station loads behind the one that plays, and until it is heard, the song of the
        // old one stays with the rest of the block. The song is read from the relay's timeline,
        // which runs ahead of the clock when the renderer takes a new connection's first seconds
        // at once, so it would clear the song before the station changes.
        if app.incoming.is_none() {
            app.track = app.session.as_ref().and_then(|session| session.track());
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
                // now and then the network is looked at again, in the background
                if app.background_scan_due() {
                    pending.push(Command::Scan);
                }
            }
            // only while something loads: the screen is drawn again for the next frame
            // what moves (a spinner, a notice that fades, a station that loads) is drawn often
            _ = spinner.tick(), if app.is_loading() || app.notice.is_some() || app.incoming.is_some() => app.tick_spinner(),
            // a buffer meter and a song only change now and then: a few times a second is enough
            _ = meters.tick(), if app.buffer.is_some() => app.tick_spinner(),
        }
    }
}

/// Runs a command in the background; its answer arrives as a [`Msg`].
fn spawn(
    command: Command,
    app: &App,
    stations: &Arc<Vec<Station>>,
    playlist: &std::path::Path,
    options: PcmOptions,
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
    let session = app.session.clone();
    Some(tokio::spawn(async move {
        let msg = execute(
            command,
            renderer,
            &stations,
            Control {
                session: session.as_ref(),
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

/// What a command needs to know about the stream that this program plays to the renderer.
#[derive(Clone, Copy)]
struct Control<'a> {
    /// The stream every station is played through, when one is playing.
    session: Option<&'a Arc<PcmSession>>,
}

/// Starts a station on the renderer, or, when a stream is playing already, switches it to the
/// station behind the one that plays.
async fn start_station(
    renderer: &Renderer,
    station: &Station,
    options: &PcmOptions,
    playing: Option<&Arc<PcmSession>>,
    events: &UnboundedSender<Msg>,
) -> Result<Msg, renderer::PlayError> {
    // A station that the renderer plays as it is, is given to it. If it will not start it, the
    // stream goes through this computer instead.
    if options.direct && renderer.plays_directly(station).await {
        match renderer.play_direct(station).await {
            Ok(()) => {
                return Ok(Msg::PlayingDirect {
                    text: format!("Playing {}", station.name),
                    station_url: station.url.clone(),
                });
            }
            Err(error) => {
                tracing::debug!(%error, "tui: the renderer would not play the station itself: relaying it");
            }
        }
    }
    // the buffer of the station is filling from now on, and is shown from now on
    let on_loading = |live| {
        let _ = events.send(Msg::Loading(live));
    };
    let text = format!("Playing {}", station.name);
    match playing {
        Some(session) => {
            let switched = session.switch(station, &on_loading).await?;
            Ok(Msg::Switched {
                text,
                station_url: station.url.clone(),
                heard_at: switched.heard_at,
                lag: switched.lag,
                lag_samples: switched.lag_samples,
            })
        }
        None => {
            let session = renderer.start_pcm(station, options, &on_loading).await?;
            Ok(Msg::Playing {
                text,
                session: Arc::new(session),
                station_url: station.url.clone(),
            })
        }
    }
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
    options: PcmOptions,
    events: &UnboundedSender<Msg>,
) -> Msg {
    let failed = |what: &str, e: &dyn std::fmt::Display| Msg::Failed(format!("{what}: {e}"));
    let transport = &renderer.transport;
    {
        let what = format!("{command:?}");
        tracing::debug!(command = %what.chars().take(40).collect::<String>(), "tui: command");
    }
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
            let started =
                start_station(&renderer, &station, &options, control.session, events).await;
            tracing::debug!(
                station = %station.name,
                ok = started.is_ok(),
                took = ?asked.elapsed(),
                "tui: switch finished"
            );
            match started {
                Ok(msg) => msg,
                // the stream has not been touched when the station did not fill: what played goes on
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
                tracing::debug!(streamed = control.session.is_some(), "tui: paused");
                Msg::Done("Paused".to_string())
            }
            Err(e) => failed("Cannot pause", &e),
        },
        Command::Resume => {
            // the stream goes on from the live point: the renderer is given a fresh address of
            // it, so that what waited in its buffers is not played
            tracing::debug!(streamed = control.session.is_some(), "tui: resume pressed");
            let result = match control.session {
                Some(session) => session.restart().await,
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
            let result = read_state(&renderer, stations).await;
            Msg::Status {
                uuid: renderer.uuid.clone(),
                result,
            }
        }
        // handled by `spawn`, or by the loop
        Command::Scan | Command::Connect(_) | Command::Check(_) | Command::CancelSwitch => {
            Msg::Failed("unexpected command".to_string())
        }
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
        .and_then(|uri| app::resolve_station(uri, stations));
    tracing::debug!(
        state = status.state.as_str(),
        uri = status.uri.as_deref().unwrap_or(""),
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
        options: PcmOptions,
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
                        // like the Marantz: plain FLAC and WAV, no Ogg
                        "<Source></Source><Sink>http-get:*:audio/flac:*,http-get:*:audio/mpeg:*,http-get:*:audio/wav:*</Sink>".to_string()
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

    /// Options for tests: a short buffer, and any free port.
    fn quick() -> PcmOptions {
        PcmOptions {
            prefill: Duration::from_millis(100),
            load_limit: Duration::from_secs(3),
            relay: streamer_core::stream::wavrelay::RelayOptions {
                port: 0,
                ..Default::default()
            },
            handoff: HandoffMode::Gapless,
            direct: true,
        }
    }

    #[tokio::test]
    async fn a_stream_that_is_not_in_the_playlist_is_reloaded_from_what_the_renderer_has() {
        let (renderer, actions) = fake_renderer("http://192.168.0.121:44575/token.wav").await;
        let msg = execute(
            Command::Resume,
            renderer,
            &playlist_stations(),
            Control { session: None },
            PcmOptions::default(),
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
            Command::AutoPlay(served_station().await),
            renderer,
            &[],
            Control { session: None },
            quick(),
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

    /// A station for the Play tests that really plays: it is served by this test.
    async fn served_station() -> Station {
        Station {
            name: "Jazz FM".to_string(),
            url: station().await,
            container: Some("Ogg FLAC".to_string()),
            ..Station::default()
        }
    }

    /// A station nothing listens at.
    fn unreachable_station() -> Station {
        Station {
            name: "Jazz FM".to_string(),
            url: "http://127.0.0.1:1/live".to_string(),
            container: Some("Ogg FLAC".to_string()),
            ..Station::default()
        }
    }

    #[tokio::test]
    async fn a_station_tells_about_its_buffer_the_moment_it_starts_loading() {
        let (renderer, _) = fake_renderer("http://127.0.0.1:1/x.wav").await;
        let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
        let msg = super::execute(
            Command::Play(served_station().await),
            renderer,
            &[],
            Control { session: None },
            quick(),
            &events,
        )
        .await;
        let Msg::Playing { session, .. } = &msg else {
            panic!("{msg:?}");
        };
        // the buffer was announced while the station was loading, before the result
        let Ok(Msg::Loading(live)) = received.try_recv() else {
            panic!("the buffer was not announced");
        };
        assert_eq!(live.status().prefill, Duration::from_millis(100));
        assert!(received.try_recv().is_err(), "once");
        // the renderer is given one address, and it is the one of the stream
        assert!(session.url().ends_with("/stream.wav"), "{}", session.url());
    }

    #[tokio::test]
    async fn a_station_that_cannot_be_reached_does_not_touch_the_renderer_that_plays() {
        let (renderer, actions) = fake_renderer("http://127.0.0.1:1/x.flac").await;
        let (events, _received) = tokio::sync::mpsc::unbounded_channel();
        let msg = super::execute(
            Command::Switch(unreachable_station()),
            renderer,
            &[],
            Control { session: None },
            quick(),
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
    async fn the_song_that_a_renderer_reports_for_a_direct_stream_is_picked_up() {
        // the renderer read the song from the stream itself and reports it
        let didl = "&lt;DIDL-Lite xmlns=&quot;urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/&quot; xmlns:dc=&quot;http://purl.org/dc/elements/1.1/&quot; xmlns:upnp=&quot;urn:schemas-upnp-org:metadata-1-0/upnp/&quot;&gt;&lt;item id=&quot;0&quot; parentID=&quot;-1&quot; restricted=&quot;1&quot;&gt;&lt;dc:title&gt;Hold Me Now&lt;/dc:title&gt;&lt;upnp:artist&gt;Thompson Twins&lt;/upnp:artist&gt;&lt;upnp:album&gt;Greatest Hits&lt;/upnp:album&gt;&lt;upnp:class&gt;object.item.audioItem&lt;/upnp:class&gt;&lt;/item&gt;&lt;/DIDL-Lite&gt;";
        let (renderer, _) = fake_renderer_saying("http://example.org/jazz", didl).await;
        let playing = read_state(&renderer, &playlist_stations()).await.unwrap();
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
        let playing = read_state(&renderer, &playlist_stations()).await.unwrap();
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
        let playing = read_state(&renderer, &playlist_stations()).await.unwrap();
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
            let playing = read_state(&renderer, &playlist_stations()).await.unwrap();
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
        let playing = read_state(&renderer, &playlist_stations()).await.unwrap();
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
        let playing = read_state(&renderer, &playlist_stations()).await.unwrap();
        assert_eq!(playing.track, None);
    }

    #[tokio::test]
    async fn resuming_a_stream_that_is_not_ours_loads_it_again() {
        // a stream that goes straight to the renderer has gone stale while paused
        let (renderer, actions) = fake_renderer("http://example.org/jazz").await;
        let msg = execute(
            Command::Resume,
            renderer,
            &playlist_stations(),
            Control { session: None },
            PcmOptions::default(),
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
    async fn pausing_only_pauses_the_renderer() {
        let (renderer, actions) = fake_renderer("http://example.org/jazz").await;
        let msg = execute(
            Command::Pause,
            renderer,
            &playlist_stations(),
            Control { session: None },
            PcmOptions::default(),
        )
        .await;
        assert!(matches!(msg, Msg::Done(_)));
        assert_eq!(*actions.lock().unwrap(), ["Pause"]);
    }

    #[tokio::test]
    async fn a_switch_tells_the_renderer_the_next_address_of_the_same_stream() {
        let (renderer, actions) = fake_renderer("http://127.0.0.1:1/x.wav").await;
        let (events, _received) = tokio::sync::mpsc::unbounded_channel();
        let first = super::execute(
            Command::Play(served_station().await),
            renderer.clone(),
            &[],
            Control { session: None },
            quick(),
            &events,
        )
        .await;
        let Msg::Playing { session, .. } = first else {
            panic!("expected playing: {first:?}");
        };
        let loaded = actions
            .lock()
            .unwrap()
            .iter()
            .filter(|a| a.as_str() == "SetAVTransportURI")
            .count();
        assert_eq!(loaded, 1);
        let second = super::execute(
            Command::Switch(served_station().await),
            renderer,
            &[],
            Control {
                session: Some(&session),
            },
            quick(),
            &events,
        )
        .await;
        let Msg::Switched {
            heard_at,
            lag_samples,
            ..
        } = second
        else {
            panic!("expected a switch: {second:?}");
        };
        assert_eq!(lag_samples, 0, "nothing was measured: it is a guess");
        assert!(
            heard_at > std::time::Instant::now(),
            "the new station is heard later"
        );
        let actions = actions.lock().unwrap();
        let count = |name: &str| actions.iter().filter(|a| a.as_str() == name).count();
        assert_eq!(count("SetAVTransportURI"), 1, "the first address, once");
        // the first address has no query, and the next one is the same (see the relay's test)
        let first_meta = actions
            .iter()
            .find(|a| a.starts_with("meta="))
            .expect("the first metadata");
        assert!(first_meta.contains("/stream.wav</res>"), "{first_meta}");
        assert_eq!(
            count("SetNextAVTransportURI"),
            1,
            "and the next one for the new station: {actions:?}"
        );
        // the renderer was told the station and its logo, not a name of our own
        let told = actions
            .iter()
            .filter(|a| a.starts_with("meta="))
            .collect::<Vec<_>>();
        assert!(told.iter().all(|m| m.contains("Jazz FM")), "{told:?}");
        assert!(told.iter().all(|m| !m.contains("Cacofone")), "{told:?}");
    }

    #[tokio::test]
    async fn a_switch_starts_the_new_station_afresh_so_the_renderer_shows_everything_right() {
        let (renderer, actions) = fake_renderer("http://127.0.0.1:1/x.wav").await;
        let (events, _received) = tokio::sync::mpsc::unbounded_channel();
        let options = PcmOptions {
            handoff: HandoffMode::FreshStart,
            ..quick()
        };
        let first = super::execute(
            Command::Play(served_station().await),
            renderer.clone(),
            &[],
            Control { session: None },
            options,
            &events,
        )
        .await;
        let Msg::Playing { session, .. } = first else {
            panic!("expected playing: {first:?}");
        };
        let mut other = served_station().await;
        other.name = "Rock FM".to_string();
        other.logo = Some("http://example.org/rock.png".to_string());
        let second = super::execute(
            Command::Switch(other),
            renderer,
            &[],
            Control {
                session: Some(&session),
            },
            options,
            &events,
        )
        .await;
        let Msg::Switched { heard_at, .. } = second else {
            panic!("expected a switch: {second:?}");
        };
        assert!(
            heard_at <= std::time::Instant::now(),
            "it plays when the renderer says it does"
        );
        let actions = actions.lock().unwrap();
        let count = |name: &str| actions.iter().filter(|a| a.as_str() == name).count();
        assert_eq!(count("SetAVTransportURI"), 2, "a start for each station");
        assert_eq!(count("SetNextAVTransportURI"), 0, "and no next stream");
        let uris: Vec<_> = actions.iter().filter(|a| a.starts_with("uri=")).collect();
        assert!(
            uris[1].contains("/stream.wav?start="),
            "the same stream, under an address not loaded before: {uris:?}"
        );
        let told: Vec<_> = actions.iter().filter(|a| a.starts_with("meta=")).collect();
        assert!(told[1].contains("Rock FM"), "{told:?}");
        assert!(told[1].contains("rock.png"), "{told:?}");
        // the served test station is 16-bit/44.1 kHz, and is sent as it is
        assert!(told[1].contains("sampleFrequency=\"44100\""), "{told:?}");
        assert!(told[1].contains("bitsPerSample=\"16\""), "{told:?}");
    }

    #[tokio::test]
    async fn a_station_the_renderer_plays_as_it_is_is_given_to_it_without_a_stream_of_ours() {
        let (renderer, actions) = fake_renderer("http://127.0.0.1:1/x.flac").await;
        let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
        // plain FLAC: the fake renderer lists audio/flac
        let mut station = served_station().await;
        station.container = Some("FLAC".to_string());
        let msg = super::execute(
            Command::Play(station.clone()),
            renderer,
            &[],
            Control { session: None },
            quick(),
            &events,
        )
        .await;
        let Msg::PlayingDirect { station_url, .. } = &msg else {
            panic!("expected a direct start: {msg:?}");
        };
        assert_eq!(station_url, &station.url);
        let actions = actions.lock().unwrap();
        assert!(
            actions.contains(&format!("uri={}", station.url)),
            "the renderer got the station's own address: {actions:?}"
        );
        assert!(received.try_recv().is_err(), "no buffer of ours is filling");
    }

    #[tokio::test]
    async fn without_direct_a_station_the_renderer_plays_itself_still_goes_through_this_computer() {
        let (renderer, _) = fake_renderer("http://127.0.0.1:1/x.flac").await;
        let (events, _received) = tokio::sync::mpsc::unbounded_channel();
        let mut station = served_station().await;
        station.container = Some("FLAC".to_string());
        let msg = super::execute(
            Command::Play(station),
            renderer,
            &[],
            Control { session: None },
            PcmOptions {
                direct: false,
                ..quick()
            },
            &events,
        )
        .await;
        assert!(matches!(msg, Msg::Playing { .. }), "{msg:?}");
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
    async fn a_station_on_the_renderer_is_known_by_its_own_address() {
        let renderer = renderer_playing("http://example.org/jazz").await;
        let playing = read_state(&renderer, &playlist_stations()).await.unwrap();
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
