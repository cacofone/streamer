//! The loop that owns the player: it takes what the page asks for, runs the player's commands
//! through the core's [`Effects`], and publishes what the page shows after every change.

use std::time::Duration;

use streamer_core::formats::{Playback, Quality};
use streamer_core::player::{Command, Effects, Event, Player};
use streamer_core::stream::pcm::OutputFormat;
use tokio::sync::{mpsc, watch};

use crate::notice::{event_text, is_echo, is_press};
use crate::view::{Cue, Extras, Notice, View};

/// How often time moves on for the player (a station whose hand-over time has come) and the
/// meters are read again.
const CLOCK_EVERY: Duration = Duration::from_millis(100);

/// What the page asks for. Every one is a call on the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Request {
    /// Play the station with this index in the playlist.
    Play(usize),
    PauseOrResume,
    Stop,
    VolumeUp,
    VolumeDown,
    ToggleMute,
    /// Check the stream of the station with this index.
    Check(usize),
    CheckAll,
    /// Search for renderers from scratch.
    SearchAgain,
    /// Look for more renderers, while the list is looked at.
    ListRenderers,
    /// Control the renderer with this index.
    ChooseRenderer(usize),
    /// Send the renderer with this index at most the format at this step of the ladder
    /// ([`OutputFormat::ladder`]); `None` is the best there is.
    /// A speaker's playback: relay or direct.
    SetPlayback(usize, Playback),
    /// A speaker's quality: a place on the ladder of formats, or `None` for Auto.
    SetQuality(usize, Option<usize>),
    /// Forget the format that was found for a speaker.
    ForgetFormat(usize),
}

impl Request {
    /// What the player does with it.
    fn apply(self, player: &mut Player) -> Vec<Command> {
        match self {
            Request::Play(index) => player.play_index(index),
            Request::PauseOrResume => player.pause_or_resume(),
            Request::Stop => player.stop(),
            Request::VolumeUp => player.volume_up(),
            Request::VolumeDown => player.volume_down(),
            Request::ToggleMute => player.toggle_mute(),
            Request::Check(index) => player.check(&[index]),
            Request::CheckAll => player.check_all(),
            Request::SearchAgain => player.search_again(),
            Request::ListRenderers => player.list_renderers(),
            Request::ChooseRenderer(index) => player.choose_renderer(index),
            Request::SetPlayback(index, playback) => {
                player.set_playback(index, playback);
                Vec::new()
            }
            Request::SetQuality(index, step) => {
                let ladder = OutputFormat::ladder();
                let quality = match step.and_then(|s| ladder.get(s).copied()) {
                    Some(format) => Quality::Fixed(format),
                    None => Quality::Auto,
                };
                player.set_quality(index, quality);
                Vec::new()
            }
            Request::ForgetFormat(index) => {
                player.forget_format_limit(index);
                Vec::new()
            }
        }
    }
}

/// What the loop publishes: what the page shows, and the stations, which change only after a
/// check.
pub(crate) struct Published {
    pub view: watch::Sender<View>,
    pub stations: watch::Sender<Vec<streamer_core::playlist::Station>>,
}

/// Runs the player until the page's side of `requests` is gone.
pub(crate) async fn run(
    mut player: Player,
    mut effects: Effects,
    mut requests: mpsc::Receiver<Request>,
    published: Published,
    playlist: Option<std::path::PathBuf>,
) {
    let mut seen = playlist.as_deref().and_then(modified);
    let mut ticks = 0u32;
    let mut last_tick = std::time::SystemTime::now();
    let mut extras = Extras::default();
    let mut counter = 0u64;
    let mut pending = vec![player.first_command()];
    let mut clock = tokio::time::interval(CLOCK_EVERY);
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        effects.run(&mut player, std::mem::take(&mut pending));
        for event in player.take_events() {
            counter += 1;
            match &event {
                Event::Selected { index } => {
                    extras.selected = Some(Cue {
                        id: counter,
                        index: *index,
                    });
                }
                Event::Checked { .. } => {
                    extras.stations_rev += 1;
                    published.stations.send_replace(player.stations().to_vec());
                }
                _ => {}
            }
            if let Some(text) = event_text(&event) {
                extras.notice = Some(Notice {
                    id: counter,
                    text,
                    error: event.is_problem(),
                    echo: is_echo(&event),
                    to: if is_press(&event) {
                        crate::server::last_press()
                    } else {
                        None
                    },
                });
            }
        }
        player.sync_meters();
        let view = View::of(&player, &extras);
        published.view.send_if_modified(|shown| {
            let changed = *shown != view;
            if changed {
                *shown = view;
            }
            changed
        });
        tokio::select! {
            request = requests.recv() => match request {
                Some(request) => pending = request.apply(&mut player),
                None => return,
            },
            input = effects.next() => pending = effects.apply(&mut player, input),
            _ = clock.tick() => {
                player.tick();
                // the clock jumped: the computer was asleep (E7)
                let now = std::time::SystemTime::now();
                if now.duration_since(last_tick).is_ok_and(|gap| gap > ASLEEP_AFTER) {
                    pending = player.woke_up();
                }
                last_tick = now;
                // the playlist file is looked at every two seconds: a station that was removed
                // from it is gone from the list (A8)
                ticks += 1;
                if ticks.is_multiple_of(20)
                    && let Some(path) = &playlist
                    && let now = modified(path)
                    && now != seen
                {
                    seen = now;
                    if let Ok(stations) = streamer_core::playlist::load(path)
                        && stations != player.stations()
                    {
                        counter += 1;
                        let removed = player.replace_stations(stations);
                        extras.stations_rev += 1;
                        published.stations.send_replace(player.stations().to_vec());
                        if !removed.is_empty() {
                            extras.removed = Some(crate::view::Removed { id: counter, urls: removed });
                        }
                    }
                }
            }
        }
    }
}

/// A gap between two ticks of the clock that is this long means the computer was asleep.
const ASLEEP_AFTER: std::time::Duration = std::time::Duration::from_secs(15);

/// When the file was last written.
fn modified(path: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use streamer_core::playlist::Station;

    fn station(name: &str) -> Station {
        Station {
            name: name.to_string(),
            url: format!("http://example.org/{name}"),
            ..Station::default()
        }
    }

    #[test]
    fn a_request_without_a_renderer_does_nothing_but_say_so() {
        let mut player = Player::new(vec![station("Jazz")], None);
        *player.search_mut() = streamer_core::player::Search::Idle;
        assert!(Request::Play(0).apply(&mut player).is_empty());
        let events = player.take_events();
        assert!(
            matches!(events.as_slice(), [Event::NoRendererSelected]),
            "{events:?}"
        );
    }

    #[test]
    fn a_check_asks_for_the_station_with_its_number() {
        let mut player = Player::new(vec![station("Jazz"), station("Rock")], None);
        assert_eq!(
            Request::Check(1).apply(&mut player),
            [Command::Check(vec![(2, station("Rock"))])]
        );
    }

    #[test]
    fn every_request_is_a_call_on_the_player() {
        use streamer_core::formats::{Playback, Quality};
        let mut player = Player::new(vec![station("Jazz")], None);
        player
            .renderers_mut()
            .push(crate::view::tests::speaker("Kitchen", "u1"));
        for request in [
            Request::PauseOrResume,
            Request::Stop,
            Request::VolumeUp,
            Request::VolumeDown,
            Request::ToggleMute,
            Request::CheckAll,
            Request::SearchAgain,
            Request::ListRenderers,
            Request::ChooseRenderer(0),
        ] {
            // none of them panics, and each answers with what the player wants done
            let _ = request.apply(&mut player);
        }
        assert!(
            Request::SetPlayback(0, Playback::Direct)
                .apply(&mut player)
                .is_empty()
        );
        assert_eq!(player.speaker_settings(0).playback, Playback::Direct);
        assert!(
            Request::SetQuality(0, Some(0))
                .apply(&mut player)
                .is_empty()
        );
        assert!(matches!(
            player.speaker_settings(0).quality,
            Quality::Fixed(_)
        ));
        assert!(Request::SetQuality(0, None).apply(&mut player).is_empty());
        assert_eq!(player.speaker_settings(0).quality, Quality::Auto);
        // a step that is not on the ladder is Auto as well
        assert!(
            Request::SetQuality(0, Some(999))
                .apply(&mut player)
                .is_empty()
        );
        assert_eq!(player.speaker_settings(0).quality, Quality::Auto);
        assert!(Request::ForgetFormat(0).apply(&mut player).is_empty());
    }

    #[tokio::test]
    async fn the_loop_publishes_what_the_page_shows_and_ends_with_the_page() {
        let player = Player::new(vec![station("Jazz"), station("Rock")], None);
        let effects = Effects::new(
            &player,
            std::path::PathBuf::from("/no/such/playlist.m3u"),
            streamer_core::session::PcmOptions::default(),
        );
        let (requests, received) = mpsc::channel(4);
        let (view_tx, mut view) = watch::channel(View::default());
        let (stations_tx, _stations) = watch::channel(player.stations().to_vec());
        let looping = tokio::spawn(run(
            player,
            effects,
            received,
            Published {
                view: view_tx,
                stations: stations_tx,
            },
            None,
        ));
        // asking to play with no speaker chosen is answered with a notice
        requests.send(Request::Play(0)).await.unwrap();
        view.changed().await.unwrap();
        let shown = view.borrow_and_update().clone();
        assert!(
            shown.notice.is_some() || shown.search == "scanning",
            "{shown:?}"
        );
        drop(requests);
        looping.await.unwrap();
    }

    /// Runs the loop over `player` until `done` holds of what the page shows.
    async fn loop_until(
        player: Player,
        playlist: Option<std::path::PathBuf>,
        requests: Vec<Request>,
        done: impl Fn(&View, &[streamer_core::playlist::Station]) -> bool,
    ) -> (View, Vec<streamer_core::playlist::Station>) {
        let effects = Effects::new(
            &player,
            playlist.clone().unwrap_or_default(),
            streamer_core::session::PcmOptions::default(),
        );
        let (tx, received) = mpsc::channel(8);
        let (view_tx, view) = watch::channel(View::default());
        let (stations_tx, stations) = watch::channel(player.stations().to_vec());
        let looping = tokio::spawn(run(
            player,
            effects,
            received,
            Published {
                view: view_tx,
                stations: stations_tx,
            },
            playlist,
        ));
        for request in requests {
            tx.send(request).await.unwrap();
        }
        for _ in 0..100 {
            let (shown, listed) = (view.borrow().clone(), stations.borrow().clone());
            if done(&shown, &listed) {
                looping.abort();
                return (shown, listed);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the page never showed it: {:?}", view.borrow());
    }

    #[tokio::test]
    async fn a_playlist_that_changes_on_disk_replaces_the_stations_and_names_the_ones_that_went() {
        let dir = std::env::temp_dir().join(format!("web-engine-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("stations.m3u");
        let mut player = Player::new(vec![station("Old")], None);
        *player.search_mut() = streamer_core::player::Search::Idle;
        let writing = file.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            std::fs::write(writing, "#EXTM3U\n#EXTINF:-1,New\nhttp://example.org/new\n").unwrap();
        });
        let (shown, listed) = loop_until(player, Some(file), Vec::new(), |view, stations| {
            view.removed.is_some() && stations.len() == 1 && stations[0].name == "New"
        })
        .await;
        assert_eq!(
            shown.removed.unwrap().urls,
            ["http://example.org/Old".to_string()]
        );
        assert_eq!(listed[0].url, "http://example.org/new");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn a_check_publishes_the_stations_again() {
        let mut player = Player::new(vec![station("Jazz")], None);
        *player.search_mut() = streamer_core::player::Search::Idle;
        // nothing listens here: the check ends at once, and says what it found
        player.stations_mut()[0].url = "http://127.0.0.1:1/live".into();
        let (shown, _) = loop_until(player, None, vec![Request::Check(0)], |view, _| {
            view.stations_rev > 0
        })
        .await;
        assert!(shown.stations_rev > 0);
    }
}
