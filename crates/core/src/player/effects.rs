//! What the commands do on the network: searching, connecting, starting and switching stations
//! (with their retries), the transport and volume controls, checking streams, and reading the
//! state of the renderer. Every answer goes back to the player as a [`Msg`].

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;

use crate::budget::Budget;
use crate::check::{self, CheckOptions, check_stations, today};
use crate::formats::FormatCaps;
use crate::formats::Playback;
use crate::playlist::{self, Station};
use crate::renderer::{self, Renderer, discover_renderers};
use crate::session::{PcmOptions, PcmSession};
use crate::upnp::VolumeChange;

use super::{
    Action, Command, Done, Failure, Fault, Msg, Player, Playing, StartFault, SwitchFailure,
};

/// How long a search for renderers takes.
const SCAN_TIME: Duration = Duration::from_secs(4);
/// How long the saved renderer is waited for at its saved address, before searching for it.
const CONNECT_TIME: Duration = crate::limits::SEARCH;

/// How many times the automatic start of the last station is tried, each with a budget of its
/// own. A renderer that was asleep answers on the network a few seconds before its player is
/// ready, and the first try can find it in that window.
const AUTOSTART_TRIES: u32 = 3;
/// How long an automatic start waits for a renderer that is waking up to answer, outside any
/// start.
const AUTOSTART_WAKE: Duration = Duration::from_secs(30);

/// How often the state of the renderer is read.
const REFRESH_EVERY: Duration = crate::limits::SYNC;

/// What [`Effects::next`] waited for.
// one is made at a time, and handed on at once: the size of the answer does not matter
#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub enum Input {
    /// The answer of a command.
    Msg(Msg),
    /// Time to read the renderer again, and now and then to look for renderers again.
    Tick,
}

/// Runs the [`Command`]s of a [`Player`] on the network, and brings their answers back.
///
/// The loop of a front end calls [`Effects::run`] with what the player asked for, and waits on
/// [`Effects::next`] (next to its own inputs) for an answer, which it hands to
/// [`Effects::apply`]:
///
/// ```no_run
/// # async fn front_end(mut player: streamer_core::player::Player, mut effects: streamer_core::player::Effects) {
/// let mut pending = vec![player.first_command()];
/// loop {
///     effects.run(&mut player, std::mem::take(&mut pending));
///     // ... show the player ...
///     let input = effects.next().await;
///     pending = effects.apply(&mut player, input);
/// }
/// # }
/// ```
pub struct Effects {
    tx: UnboundedSender<Msg>,
    rx: UnboundedReceiver<Msg>,
    /// The stations that the renderer's state is matched against.
    stations: Arc<Vec<Station>>,
    /// The playlist file, where checks record what they find.
    playlist: PathBuf,
    options: PcmOptions,
    /// What the renderers are found to take: the player's memory, shared.
    caps: FormatCaps,
    /// An automatic start, which may be waiting to try again.
    autoplay: Option<JoinHandle<()>>,
    ticker: tokio::time::Interval,
}

impl Effects {
    /// Runs the commands of `player`, whose stations come from the file `playlist`. Must be
    /// called inside a Tokio runtime.
    pub fn new(player: &Player, playlist: PathBuf, options: PcmOptions) -> Effects {
        let (tx, rx) = unbounded_channel();
        let mut ticker = tokio::time::interval(REFRESH_EVERY);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut options = options;
        if player.fifo_pause() {
            // the buffer is the FIFO of `BUFFER` seconds (P2)
            options.relay.buffer = Some(player.limits().buffer);
        }
        Effects {
            tx,
            rx,
            stations: Arc::new(player.stations().to_vec()),
            playlist,
            options,
            caps: player.format_caps(),
            autoplay: None,
            ticker,
        }
    }

    /// Starts what the player asked for (what of it the player admits: see
    /// [`Player::admit`]), and writes what changed into the configuration file.
    pub fn run(&mut self, player: &mut Player, commands: Vec<Command>) {
        for command in player.admit(commands) {
            // an automatic start that is waiting to try again must not come back later and
            // replace what the user has started or stopped meanwhile
            if command.replaces_automatic_start()
                && let Some(task) = self.autoplay.take()
            {
                task.abort();
            }
            let is_auto = command.is_automatic();
            let task = spawn(
                command,
                player,
                &self.stations,
                &self.playlist,
                self.options,
                &self.caps,
                &self.tx,
            );
            if is_auto {
                self.autoplay = task;
            }
        }
        player.save_config();
    }

    /// Waits for the next answer, or for the time to read the renderer again. Cancel-safe: it
    /// can be one branch of a `tokio::select!`.
    pub async fn next(&mut self) -> Input {
        tokio::select! {
            Some(msg) = self.rx.recv() => Input::Msg(msg),
            _ = self.ticker.tick() => Input::Tick,
        }
    }

    /// Hands what [`Effects::next`] gave to the player, and returns what to do next.
    pub fn apply(&mut self, player: &mut Player, input: Input) -> Vec<Command> {
        match input {
            Input::Msg(msg) => {
                let checked = matches!(msg, Msg::Checked { .. });
                let commands = player.on_msg(msg);
                if checked {
                    // what the renderer's state is matched against has changed
                    self.stations = Arc::new(player.stations().to_vec());
                }
                commands
            }
            Input::Tick => {
                let mut commands = Vec::new();
                if player.active_renderer().is_some() {
                    commands.push(Command::Refresh);
                }
                // now and then the network is looked at again, in the background
                if player.background_scan_due() {
                    commands.push(Command::Scan);
                }
                commands
            }
        }
    }
}

/// Runs a command in the background; its answer arrives as a [`Msg`].
fn spawn(
    command: Command,
    player: &Player,
    stations: &Arc<Vec<Station>>,
    playlist: &std::path::Path,
    options: PcmOptions,
    caps: &FormatCaps,
    tx: &UnboundedSender<Msg>,
) -> Option<tokio::task::JoinHandle<()>> {
    let tx = tx.clone();
    let caps = caps.clone();
    if command == Command::CancelSwitch {
        // nothing to run: the player gave the station up, and a start that waits to try again
        // has been taken back by `Effects::run`
        return None;
    }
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
    if let Command::StopSpeaker(uuid) = &command {
        // the speaker that was left: stopped at once, whatever it answers
        let old = player.renderers().iter().find(|r| &r.uuid == uuid)?.clone();
        tokio::spawn(async move {
            let _ = old.transport.stop().await;
        });
        return None;
    }
    let limits = player.limits();
    if let Command::MoveTo(station) = command {
        let renderer = player.active_renderer().cloned()?;
        let live = player.kept_buffer();
        return Some(tokio::spawn(async move {
            let msg = move_stream(&renderer, &station, live, options, &caps, limits).await;
            let _ = tx.send(msg);
        }));
    }
    if command == Command::ResumeBuffered {
        let renderer = player.active_renderer().cloned()?;
        let session = player.session().cloned()?;
        return Some(tokio::spawn(async move {
            let result = tokio::time::timeout(limits.speaker_start, session.resume_buffered())
                .await
                .unwrap_or(Err(crate::upnp::ControlError::Stuck));
            if result.is_err() {
                renderer.transport.stop_in_background();
            }
            let msg = match result {
                Ok(()) => Msg::Done(Done::Resumed),
                Err(e) => failed(Action::Play, &e),
            };
            let _ = tx.send(msg);
        }));
    }
    let renderer = player.active_renderer().cloned()?;
    let stations = Arc::clone(stations);
    let session = player.session().cloned();
    Some(tokio::spawn(async move {
        let msg = execute(
            command,
            renderer,
            &stations,
            Control {
                session: session.as_ref(),
            },
            options,
            &caps,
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
    let updates = check::updates(&checked, &today());
    // the file is read again, so that changes made outside meanwhile are not lost
    let saved = playlist::update_file(playlist, &updates).map_err(|e| e.to_string());
    // a single station: what was found, for the status line
    let detail = match <[_; 1]>::try_from(checked) {
        Ok([only]) => Some(only),
        Err(_) => None,
    };
    Msg::Checked {
        updates,
        ok,
        failed,
        detail,
        saved,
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
    caps: &FormatCaps,
    playing: Option<&Arc<PcmSession>>,
    events: &UnboundedSender<Msg>,
    budget: Budget,
) -> Result<Msg, renderer::PlayError> {
    // A speaker that is set to Direct is given the station's own address, and nothing else is
    // tried: when it will not play it, that is told, with the way out.
    // (a card of this computer has no address to give: it is always played through the relay)
    if playing.is_none()
        && !renderer.is_local()
        && caps.settings(&renderer.uuid).playback == Playback::Direct
    {
        return match renderer.play_direct(station, budget).await {
            Ok(()) => Ok(Msg::PlayingDirect {
                station: station.name.clone(),
                station_url: station.url.clone(),
            }),
            Err(error) => Err(renderer::PlayError::Unsupported(format!(
                "{} is set to Direct, so it was given the station's own address ({}) and had to play it itself, which it could not: {error}. {}Set Playback to Relay in the settings of this speaker",
                renderer.name,
                station.url,
                if station.url.starts_with("https:") {
                    "Many speakers cannot play an https address. "
                } else {
                    ""
                }
            ))),
        };
    }
    // the buffer of the station is filling from now on, and is shown from now on
    let on_loading = |live| {
        let _ = events.send(Msg::Loading(live));
    };
    let on_lower = || {
        let _ = events.send(Msg::LowerQuality {
            station: station.name.clone(),
        });
    };
    match playing {
        Some(session) => {
            let switched = session.switch(station, &on_loading).await?;
            Ok(Msg::Switched {
                station: station.name.clone(),
                station_url: station.url.clone(),
                heard_at: switched.heard_at,
                lag: switched.lag,
                lag_samples: switched.lag_samples,
            })
        }
        None => {
            let session = renderer
                .start_pcm(station, options, caps, budget, &on_loading, &on_lower)
                .await?;
            Ok(Msg::Playing {
                station: station.name.clone(),
                session: Arc::new(session),
                station_url: station.url.clone(),
            })
        }
    }
}

/// Why a start failed, in words that say what to do: which side did not answer, and where a
/// setting of the speaker is the way out.
fn explain(error: &renderer::PlayError, quality: crate::formats::Quality) -> String {
    use crate::upnp::ControlError;
    match error {
        renderer::PlayError::Stream(crate::stream::StreamError::Timeout) => {
            "the station did not start in time: it may be down".to_string()
        }
        renderer::PlayError::Control(ControlError::Stuck) => {
            "the renderer did not ask for the stream: it may be asleep or not reachable".to_string()
        }
        renderer::PlayError::Control(ControlError::Refused) => match quality {
            crate::formats::Quality::Fixed(_) => {
                "the renderer took the stream and would not play it. Set the quality of this speaker to Auto".to_string()
            }
            crate::formats::Quality::Auto => {
                "the renderer took the stream and would not play it, not even at 16-bit/44.1 kHz".to_string()
            }
        },
        other => other.to_string(),
    }
}

/// Who is at fault when a start failed (R17).
fn start_fault(error: &renderer::PlayError) -> StartFault {
    use crate::upnp::ControlError;
    match error {
        renderer::PlayError::Stream(_) => StartFault::Station,
        renderer::PlayError::Control(ControlError::Refused)
        | renderer::PlayError::Unsupported(_) => StartFault::Stream,
        renderer::PlayError::Control(_) => StartFault::Speaker,
    }
}

/// Tells the player that a start is being tried again.
fn tell_retry(events: &UnboundedSender<Msg>, station: &Station) {
    let _ = events.send(Msg::Retrying {
        station: station.name.clone(),
    });
}

/// Waits until the renderer answers and is idle, for at most `limit`: a renderer that is waking
/// up answers before its player is ready.
async fn wait_until_ready(renderer: &Renderer, limit: Duration) {
    let from = tokio::time::Instant::now();
    let until = from + limit;
    tracing::debug!(?limit, "player: waiting for the speaker to answer");
    while tokio::time::Instant::now() < until {
        if matches!(renderer.transport.state().await, Ok(state) if state.is_idle()) {
            tracing::debug!(after = ?from.elapsed(), "player: the speaker answers");
            return;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    tracing::debug!(?limit, "player: the speaker did not answer in time");
}

/// Starts a station, with a budget of 15 s. `tries` is how many starts, each with a budget of
/// its own: a renderer is waited for between them, outside any budget.
async fn play(
    renderer: &Renderer,
    station: &Station,
    options: &PcmOptions,
    caps: &FormatCaps,
    events: &UnboundedSender<Msg>,
    tries: u32,
) -> Msg {
    let mut done = 1;
    loop {
        let budget = Budget::start();
        match start_station(renderer, station, options, caps, None, events, budget).await {
            Ok(msg) => return msg,
            // a station that is down is not tried again: waiting for the speaker would not help
            Err(error) if done < tries && start_fault(&error) != StartFault::Station => {
                tracing::info!(attempt = done, fault = ?start_fault(&error), %error, "player: the start failed, waiting for the speaker and trying again");
                tell_retry(events, station);
                wait_until_ready(renderer, AUTOSTART_WAKE).await;
                done += 1;
            }
            Err(error) => {
                tracing::info!(attempt = done, fault = ?start_fault(&error), %error, "player: the start failed");
                let quality = caps.settings(&renderer.uuid).quality;
                return Msg::StartFailed {
                    station: station.name.clone(),
                    fault: start_fault(&error),
                    error: explain(&error, quality),
                };
            }
        }
    }
}

/// Moves the running stream over to another station.
async fn switch(
    renderer: &Renderer,
    station: &Station,
    options: &PcmOptions,
    caps: &FormatCaps,
    session: Option<&Arc<PcmSession>>,
    events: &UnboundedSender<Msg>,
) -> Msg {
    let asked = std::time::Instant::now();
    tracing::debug!(station = %station.name, "player: switch asked");
    let started = start_station(
        renderer,
        station,
        options,
        caps,
        session,
        events,
        Budget::start(),
    )
    .await;
    tracing::debug!(
        station = %station.name,
        ok = started.is_ok(),
        took = ?asked.elapsed(),
        "player: switch finished"
    );
    match started {
        Ok(msg) => msg,
        // the stream has not been touched when the station did not fill: what played goes on
        Err(e @ renderer::PlayError::Stream(_)) => Msg::SwitchFailed {
            station: station.name.clone(),
            failure: SwitchFailure::Station(e.to_string()),
        },
        Err(e) => Msg::SwitchFailed {
            station: station.name.clone(),
            failure: SwitchFailure::Renderer(explain(&e, caps.settings(&renderer.uuid).quality)),
        },
    }
}

/// Plays the station on the speaker from the buffer that was kept (B4, B4a, P3): the speaker is
/// given the stream, and when it sounds the buffer is fed to it from its oldest block. A speaker
/// that plays direct is given the station's own address instead, and plays live.
async fn move_stream(
    renderer: &Renderer,
    station: &Station,
    live: Option<Arc<crate::stream::live::Live>>,
    options: PcmOptions,
    caps: &FormatCaps,
    limits: crate::limits::Limits,
) -> Msg {
    use crate::upnp::ControlError;
    let direct = !renderer.is_local() && caps.settings(&renderer.uuid).playback == Playback::Direct;
    let started = tokio::time::timeout(limits.speaker_start, async {
        if direct {
            return renderer
                .play_direct(station, Budget::start())
                .await
                .map(|()| None);
        }
        let Some(live) = live else {
            return Err(renderer::PlayError::Unsupported(
                "the buffer of the station is gone".into(),
            ));
        };
        renderer
            .start_pcm_from(live, station, &options, caps, Budget::start())
            .await
            .map(Some)
    })
    .await;
    match started {
        Ok(Ok(Some(session))) => Msg::Playing {
            station: station.name.clone(),
            session: Arc::new(session),
            station_url: station.url.clone(),
        },
        Ok(Ok(None)) => Msg::PlayingDirect {
            station: station.name.clone(),
            station_url: station.url.clone(),
        },
        Ok(Err(error)) => {
            let fault = match &error {
                renderer::PlayError::Unsupported(_)
                | renderer::PlayError::Control(ControlError::Refused)
                | renderer::PlayError::Control(ControlError::Fault { .. }) => Fault::Stream,
                _ => Fault::Speaker,
            };
            let quality = caps.settings(&renderer.uuid).quality;
            Msg::MoveFailed {
                fault,
                error: explain(&error, quality),
            }
        }
        Err(_) => {
            renderer.transport.stop_in_background();
            Msg::MoveFailed {
                fault: Fault::Speaker,
                error: "the speaker did not answer".to_string(),
            }
        }
    }
}

/// Goes on from the live point: the renderer is given a fresh address of the stream, so that
/// what waited in its buffers is not played.
async fn resume(
    renderer: &Renderer,
    stations: &[Station],
    session: Option<&Arc<PcmSession>>,
) -> Msg {
    tracing::debug!(streamed = session.is_some(), "player: resume pressed");
    let result = match session {
        Some(session) => session.restart().await,
        None => renderer::resume(&renderer.transport, stations).await,
    };
    tracing::debug!(ok = result.is_ok(), "player: resume done");
    match result {
        Ok(()) => Msg::Done(Done::Resumed),
        Err(e) => failed(Action::Play, &e),
    }
}

/// A failed action, for the person to read.
fn failed(action: Action, e: &dyn std::fmt::Display) -> Msg {
    Msg::Failed(Failure::Failed {
        action,
        error: e.to_string(),
    })
}

async fn execute(
    command: Command,
    renderer: Renderer,
    stations: &[Station],
    control: Control<'_>,
    options: PcmOptions,
    caps: &FormatCaps,
    events: &UnboundedSender<Msg>,
) -> Msg {
    let transport = &renderer.transport;
    {
        let what = format!("{command:?}");
        tracing::debug!(command = %what.chars().take(40).collect::<String>(), "player: command");
    }
    match command {
        // a speaker that was asleep answers late: one more start, after it is awake
        Command::Play(station) => play(&renderer, &station, &options, caps, events, 2).await,
        Command::Switch(station) => {
            switch(&renderer, &station, &options, caps, control.session, events).await
        }
        Command::AutoPlay(station) => {
            play(&renderer, &station, &options, caps, events, AUTOSTART_TRIES).await
        }
        Command::Pause => match transport.pause().await {
            Ok(()) => {
                tracing::debug!(streamed = control.session.is_some(), "player: paused");
                Msg::Done(Done::Paused)
            }
            Err(e) => failed(Action::Pause, &e),
        },
        Command::Resume => resume(&renderer, stations, control.session).await,
        Command::Stop => match transport.stop().await {
            Ok(()) => Msg::Stopped,
            Err(e) => failed(Action::Stop, &e),
        },
        Command::Volume(step) => {
            let Some(control) = &renderer.volume else {
                return Msg::Failed(Failure::NoVolumeControl);
            };
            match control.change_volume(VolumeChange::Step(step)).await {
                Ok(target) => Msg::Done(Done::Volume(target)),
                Err(e) => failed(Action::Volume, &e),
            }
        }
        Command::Mute(muted) => {
            let Some(control) = &renderer.volume else {
                return Msg::Failed(Failure::NoVolumeControl);
            };
            match control.set_muted(muted).await {
                Ok(()) => Msg::Done(Done::Muted(muted)),
                Err(e) => failed(Action::Mute, &e),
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
        Command::Scan
        | Command::Connect(_)
        | Command::Check(_)
        | Command::CancelSwitch
        | Command::ResumeBuffered
        | Command::MoveTo(_)
        | Command::StopSpeaker(_) => Msg::Failed(Failure::Unexpected),
    }
}

async fn read_state(renderer: &Renderer, stations: &[Station]) -> Result<Playing, String> {
    let status = renderer
        .transport
        .status()
        .await
        .map_err(|e| e.to_string())?;
    // volume is optional: some renderers have none or refuse it
    let (volume, muted) = match &renderer.volume {
        Some(control) => (control.volume().await.ok(), control.muted().await.ok()),
        None => (None, None),
    };
    let known = status
        .uri
        .as_deref()
        .and_then(|uri| playlist::find_by_url(stations, uri));
    tracing::debug!(
        state = status.state.as_str(),
        uri = status.uri.as_deref().unwrap_or(""),
        known = known.map(|s| s.name.as_str()).unwrap_or(""),
        "player: the renderer was read"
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
    let reported = crate::stream::TrackInfo {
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
        title: known
            .map(|s| s.name.clone())
            .or(status.title.as_deref().and_then(crate::stream::clean_value)),
        quality: known.map(Station::quality).filter(|q| !q.is_empty()),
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
mod tests;
