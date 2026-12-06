//! The event loop: reads keys and answers, draws the screen, and hands commands to [`effects`].

use std::sync::Arc;
use std::time::Duration;

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEvent, KeyEventKind};
use streamer_core::session::PcmOptions;
use tokio::sync::mpsc::unbounded_channel;

use crate::app::{App, Command, Msg};
use crate::{effects, ui};

/// How long a frame of the spinner stays.
const SPINNER_EVERY: Duration = Duration::from_millis(100);
/// How often the screen is drawn again for a buffer meter and a song, when nothing else moves.
const METERS_EVERY: Duration = Duration::from_millis(500);

/// How often the state of the renderer is read.
const REFRESH_EVERY: Duration = Duration::from_secs(2);

pub async fn run(
    terminal: &mut DefaultTerminal,
    mut app: App,
    playlist: &std::path::Path,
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

    let mut stations = Arc::new(app.list.stations.clone());
    let mut ticker = tokio::time::interval(REFRESH_EVERY);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut spinner = tokio::time::interval(SPINNER_EVERY);
    spinner.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut meters = tokio::time::interval(METERS_EVERY);
    meters.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut pending = vec![app.first_command()];
    let mut autoplay: Option<tokio::task::JoinHandle<()>> = None;

    loop {
        // what to run is the app's decision (a refresh already under way is not asked twice);
        // here the tasks are only started
        for command in app.admit(std::mem::take(&mut pending)) {
            // an automatic start that is waiting to try again must not come back later and
            // replace what the user has started or stopped meanwhile
            if command.replaces_automatic_start()
                && let Some(task) = autoplay.take()
            {
                task.abort();
            }
            let is_auto = command.is_automatic();
            let task = effects::spawn(command, &app, &stations, playlist, options, &msg_tx);
            if is_auto {
                autoplay = task;
            }
        }
        app.save_config();
        app.sync_meters();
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
                pending = app.on_msg(msg);
                if checked {
                    // what the renderer's state is matched against has changed
                    stations = Arc::new(app.list.stations.clone());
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
            _ = spinner.tick(), if app.is_loading() || app.notice.is_some() || app.incoming().is_some() => app.tick_spinner(),
            // a buffer meter and a song only change now and then: a few times a second is enough
            _ = meters.tick(), if app.buffer.is_some() => app.tick_spinner(),
        }
    }
}
