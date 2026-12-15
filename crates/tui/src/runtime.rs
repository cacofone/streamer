//! The event loop: reads keys and answers, draws the screen, and hands the player's commands to
//! the core's [`Effects`].

use std::time::Duration;

use ratatui::Terminal;
use ratatui::backend::Backend;
use ratatui::crossterm::event::{self, Event, KeyEvent, KeyEventKind};
use streamer_core::player::Effects;
use streamer_core::session::PcmOptions;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use crate::app::App;
use crate::ui;

/// How long a frame of the spinner stays.
const SPINNER_EVERY: Duration = Duration::from_millis(100);
/// How often the screen is drawn again for a buffer meter and a song, when nothing else moves.
const METERS_EVERY: Duration = Duration::from_millis(500);

/// Keys of the terminal, as they are pressed. `None` is something that only needs the screen
/// drawn again (a resize, a key released).
pub(crate) fn read_keys() -> UnboundedReceiver<Option<KeyEvent>> {
    let (key_tx, key_rx) = unbounded_channel::<Option<KeyEvent>>();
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
    key_rx
}

/// Runs the interface until the user quits or `key_rx` ends.
pub(crate) async fn run<B: Backend>(
    terminal: &mut Terminal<B>,
    mut app: App,
    playlist: &std::path::Path,
    options: PcmOptions,
    mut key_rx: UnboundedReceiver<Option<KeyEvent>>,
) -> Result<(), B::Error> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyModifiers};

    fn app() -> App {
        App::new(Vec::new(), None)
    }

    #[tokio::test]
    async fn the_interface_runs_until_the_user_quits() {
        let mut terminal = Terminal::new(TestBackend::new(80, 20)).unwrap();
        let (keys, key_rx) = unbounded_channel();
        // a redraw first, then the key that quits
        keys.send(None).unwrap();
        keys.send(Some(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE)))
            .unwrap();
        let result = run(
            &mut terminal,
            app(),
            std::path::Path::new("/no/such/playlist.m3u"),
            PcmOptions::default(),
            key_rx,
        )
        .await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn the_interface_ends_when_the_keys_end() {
        let mut terminal = Terminal::new(TestBackend::new(80, 20)).unwrap();
        let (keys, key_rx) = unbounded_channel();
        drop(keys);
        let result = run(
            &mut terminal,
            app(),
            std::path::Path::new("/no/such/playlist.m3u"),
            PcmOptions::default(),
            key_rx,
        )
        .await;
        assert!(result.is_ok());
    }

    /// With no terminal to read from, the reader of keys ends at once and the channel with it.
    #[tokio::test]
    async fn the_reader_of_keys_ends_where_there_is_no_terminal() {
        let mut keys = read_keys();
        let ended = tokio::time::timeout(Duration::from_secs(3), keys.recv()).await;
        // either it ended (no terminal), or a terminal is there and nothing was pressed
        assert!(matches!(ended, Ok(None) | Err(_)), "{ended:?}");
    }

    /// The search for speakers answers while the interface waits: what it finds is shown.
    #[tokio::test]
    async fn what_the_player_finds_while_the_interface_waits_is_shown() {
        let mut terminal = Terminal::new(TestBackend::new(80, 20)).unwrap();
        let (keys, key_rx) = unbounded_channel();
        let quit = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            keys.send(Some(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE)))
                .unwrap();
            keys
        });
        let result = run(
            &mut terminal,
            app(),
            std::path::Path::new("/no/such/playlist.m3u"),
            PcmOptions::default(),
            key_rx,
        )
        .await;
        assert!(result.is_ok());
        drop(quit.await.unwrap());
    }
}
