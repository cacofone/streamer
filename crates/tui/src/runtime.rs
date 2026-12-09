//! The event loop: reads keys and answers, draws the screen, and hands the player's commands to
//! the core's [`Effects`].

use std::time::Duration;

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEvent, KeyEventKind};
use streamer_core::player::Effects;
use streamer_core::session::PcmOptions;
use tokio::sync::mpsc::unbounded_channel;

use crate::app::App;
use crate::ui;

/// How long a frame of the spinner stays.
const SPINNER_EVERY: Duration = Duration::from_millis(100);
/// How often the screen is drawn again for a buffer meter and a song, when nothing else moves.
const METERS_EVERY: Duration = Duration::from_millis(500);

pub(crate) async fn run(
    terminal: &mut DefaultTerminal,
    mut app: App,
    playlist: &std::path::Path,
    options: PcmOptions,
) -> std::io::Result<()> {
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

    let mut effects = Effects::new(&app.player, playlist.to_path_buf(), options);
    let mut spinner = tokio::time::interval(SPINNER_EVERY);
    spinner.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut meters = tokio::time::interval(METERS_EVERY);
    meters.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut pending = vec![app.player.first_command()];

    loop {
        // what to run, and what to save, is the player's decision; here it is only handed over
        effects.run(&mut app.player, std::mem::take(&mut pending));
        app.show_events();
        app.player.sync_meters();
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
            input = effects.next() => {
                pending = effects.apply(&mut app.player, input);
                app.show_events();
            }
            // what moves (a spinner, a notice that fades, a station that loads) is drawn often
            _ = spinner.tick(), if app.player.is_loading() || app.notice.is_some() || app.player.incoming().is_some() => app.tick_spinner(),
            // a buffer meter and a song only change now and then: a few times a second is enough
            _ = meters.tick(), if app.player.buffer().is_some() => app.tick_spinner(),
        }
    }
}
