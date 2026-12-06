//! Starting stations on the renderer: what is being started, the station that loads behind the
//! one that plays, and the hand-over to it.

use std::sync::Arc;

use streamer_core::config::SavedState;
use streamer_core::playlist::{self, Station};
use streamer_core::session::PcmSession;
use streamer_core::stream::TrackInfo;
use streamer_core::stream::live::{Live, LiveStatus};
use streamer_core::upnp::TransportState;

use super::{App, Command, Playing};

/// A station that is being loaded while another one still plays.
pub struct Incoming {
    /// Its name.
    pub name: String,
    /// Its buffer, once it exists.
    pub live: Option<Arc<Live>>,
    /// How full its buffer is: read again for every draw.
    pub buffer: Option<LiveStatus>,
}

/// The stream went over to a station that loaded behind the one that played. The renderer still
/// plays what it holds of the old one until `at`.
pub struct Handover {
    /// When the new station is heard.
    pub at: std::time::Instant,
    /// The name of the station.
    pub station: String,
    /// The address of the station, in the playlist.
    pub station_url: String,
}

/// A station that loads behind the one that plays: the one that plays is shown as it was until
/// the new one is heard.
pub struct Switch {
    pub incoming: Incoming,
    /// When Enter was pressed on the station.
    pub asked: std::time::Instant,
    /// Set once the stream has gone over: the top block is the one of the station that is still
    /// heard until then.
    pub handover: Option<Handover>,
}

/// What this program is doing to start a station on the renderer. Only one of these is true at a
/// time, so the screen can never be in two of them at once.
#[derive(Default)]
pub enum Playback {
    /// Nothing is being started; what plays is what the renderer says.
    #[default]
    Idle,
    /// The station that was paused when the program was left last (its address): it is shown as
    /// paused, and the resume key starts it, but nothing has been sent to the renderer.
    Held(String),
    /// A station was just asked for and is not playing yet.
    Starting {
        /// Its name.
        name: String,
        /// Its buffer, while it loads: it has no session yet.
        loading: Option<Arc<Live>>,
    },
    /// A paused station is being resumed and is not playing again yet.
    Resuming,
    /// A station is loading behind the one that plays, or the stream went over to it.
    Switching(Switch),
}

/// What the renderer already does with the station that is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Already {
    Starting,
    Resuming,
    Playing,
}

impl Already {
    /// As it is told on the status line: `Jazz is already playing`.
    pub(super) fn word(self) -> &'static str {
        match self {
            Already::Starting => "starting",
            Already::Resuming => "resuming",
            Already::Playing => "playing",
        }
    }
}

impl App {
    /// What the renderer already does with this station, if it plays it, starts it or resumes
    /// it. A station that is paused or stopped is none of these: asking for it starts it again.
    pub(super) fn already(&self, station: &Station) -> Option<Already> {
        let starting = match &self.playback {
            Playback::Starting { name, .. } => *name == station.name,
            Playback::Switching(switch) => switch.incoming.name == station.name,
            _ => false,
        };
        if starting {
            return Some(Already::Starting);
        }
        let loaded = self.playing.as_ref().and_then(|p| p.station_url.as_deref())
            == Some(station.url.as_str());
        match (
            loaded,
            matches!(self.playback, Playback::Resuming),
            self.is_playing(),
        ) {
            (true, true, _) => Some(Already::Resuming),
            (true, false, true) => Some(Already::Playing),
            _ => None,
        }
    }

    /// A station started on the renderer, in a new session.
    pub(super) fn apply_started(
        &mut self,
        station: &str,
        session: Arc<PcmSession>,
        station_url: String,
    ) -> Vec<Command> {
        self.playback = Playback::Idle;
        self.last_started = Some(station_url);
        self.session = Some(session);
        self.info(format!("Playing {station}"));
        vec![Command::Refresh]
    }

    /// The station that loaded behind the one that played is the one that is heard now: the top
    /// block shows it, with its buffer. `trigger` says why now, for the log.
    pub(super) fn apply_switched(
        &mut self,
        station: &str,
        station_url: String,
        trigger: &str,
    ) -> Vec<Command> {
        let asked = match &self.playback {
            Playback::Switching(switch) => Some(switch.asked),
            _ => None,
        };
        self.playback = Playback::Idle;
        self.last_started = Some(station_url);
        tracing::debug!(
            trigger,
            since_enter = ?asked.map(|t| t.elapsed()),
            "tui: the new station is shown"
        );
        self.info(format!("Playing {station}"));
        vec![Command::Refresh]
    }

    /// Shows the station that is heard now, when it was waiting for the old one to be played
    /// out. Returns whether it did.
    pub(super) fn flush_handover(&mut self, trigger: &str) -> bool {
        let Playback::Switching(switch) = &mut self.playback else {
            return false;
        };
        let Some(handover) = switch.handover.take() else {
            return false;
        };
        self.apply_switched(&handover.station, handover.station_url, trigger);
        self.refresh_wanted = true;
        true
    }

    /// How long until the station that is loading behind the one that plays is heard, once the
    /// stream has gone over to it.
    pub fn plays_in(&self) -> Option<std::time::Duration> {
        let Playback::Switching(Switch {
            handover: Some(handover),
            ..
        }) = &self.playback
        else {
            return None;
        };
        Some(
            handover
                .at
                .saturating_duration_since(std::time::Instant::now()),
        )
    }

    /// Notes that the station that was started here plays or is paused, as the renderer says,
    /// so that the file says what it was doing when the program is left.
    pub(super) fn note_station_state(&mut self, playing: &Playing) {
        if matches!(
            self.playback,
            Playback::Starting { .. } | Playback::Resuming
        ) || self.last_started.is_none()
        {
            return;
        }
        if playing.station_url.as_deref() != self.last_started.as_deref() {
            return;
        }
        match playing.state {
            TransportState::Playing => self.station_state = SavedState::Playing,
            TransportState::Paused => self.station_state = SavedState::Paused,
            _ => {}
        }
    }

    /// The song to show.
    ///
    /// A stream that goes through the relay has its song from the relay, which read it from the
    /// stream, and only from there: what the renderer reports back is what it was told, which
    /// is the name of the station when the station says no song, and that is no song. For a stream
    /// that goes straight to the renderer, it is what the renderer reports, which it read from
    /// the stream itself.
    pub fn current_track(&self) -> Option<&TrackInfo> {
        // a song with nothing in it is no song
        if let Some(song) = self.track.as_ref().filter(|t| !t.is_empty()) {
            return Some(song);
        }
        if self.session.is_some() {
            // through the stream of this program: what the renderer reports is only what it
            // was told
            return None;
        }
        self.playing
            .as_ref()
            .and_then(|p| p.track.as_ref())
            .filter(|t| !t.is_empty())
    }

    /// Whether a station is loading behind the one that plays, and the stream has not gone over
    /// to it yet.
    pub fn is_switching(&self) -> bool {
        matches!(self.playback, Playback::Switching(_))
    }

    /// Whether a station is loading behind the one that plays, and the stream has not gone over
    /// to it yet.
    pub fn is_tuning(&self) -> bool {
        matches!(&self.playback, Playback::Switching(switch) if switch.handover.is_none())
    }

    /// Gives up the station that loads behind the one that plays; it goes on.
    pub(super) fn cancel_switch(&mut self) -> Vec<Command> {
        self.playback = Playback::Idle;
        self.info("Cancelled: the station that plays goes on");
        vec![Command::CancelSwitch]
    }

    /// The name of the station that was just asked for and is not playing yet.
    pub fn starting_name(&self) -> Option<&str> {
        match &self.playback {
            Playback::Starting { name, .. } => Some(name),
            _ => None,
        }
    }

    /// Whether a paused station is being resumed and is not playing again yet.
    pub fn is_resuming(&self) -> bool {
        matches!(self.playback, Playback::Resuming)
    }

    /// The station that is loading behind the one that plays, if there is one.
    pub fn incoming(&self) -> Option<&Incoming> {
        match &self.playback {
            Playback::Switching(switch) => Some(&switch.incoming),
            _ => None,
        }
    }

    /// Whether the renderer is playing.
    pub fn is_playing(&self) -> bool {
        self.playing.as_ref().is_some_and(|p| p.state.is_playing())
    }

    /// What the `p` key does now, for the line of key hints: `pause` while playing, `resume`
    /// otherwise.
    pub fn pause_key_action(&self) -> &'static str {
        if self.is_playing() { "pause" } else { "resume" }
    }

    /// Whether something is loading: a station asked for, a paused one resumed, or a loading
    /// state reported by the renderer. The top block shows a spinner meanwhile.
    pub fn is_loading(&self) -> bool {
        matches!(
            self.playback,
            Playback::Starting { .. } | Playback::Resuming
        ) || self
            .playing
            .as_ref()
            .is_some_and(|p| p.state.is_transitioning())
    }

    /// Moves the spinner on by one frame, while something is loading.
    pub fn tick_spinner(&mut self) {
        if self.plays_in().is_some_and(|left| left.is_zero()) {
            self.flush_handover("timer");
        }
        // a notice that has faded away is taken off
        if self.notice.as_ref().is_some_and(|n| n.strength() <= 0.0) {
            self.notice = None;
        }
        if self.is_loading() {
            self.spinner_frame = self.spinner_frame.wrapping_add(1);
        }
    }

    /// Runs `commands` only when a renderer is chosen; otherwise says what to do.
    /// Starts a station: from now on until it plays, the top block says it is loading.
    pub(super) fn start(&mut self, station: Station) -> Command {
        // While one of our stations plays it goes on until the new station is ready. Something
        // else that plays (another input of the renderer, say) has nothing to hand over: the new
        // station starts afresh.
        let ours = self
            .playing
            .as_ref()
            .is_some_and(|p| p.station_url.is_some());
        if ours
            && self.is_playing()
            && !matches!(
                self.playback,
                Playback::Starting { .. } | Playback::Resuming
            )
        {
            self.station_state = SavedState::Playing;
            self.playback = Playback::Switching(Switch {
                incoming: Incoming {
                    name: station.name.clone(),
                    live: None,
                    buffer: None,
                },
                asked: std::time::Instant::now(),
                handover: None,
            });
            self.info(format!(
                "Loading {}: what plays goes on until it is ready",
                station.name
            ));
            return Command::Switch(station);
        }
        self.begin_loading(&station);
        Command::Play(station)
    }

    pub(super) fn begin_loading(&mut self, station: &Station) {
        // a station that was loading behind the old one is given up: this one replaces both, and
        // its buffer is the main one
        self.playback = Playback::Starting {
            name: station.name.clone(),
            loading: None,
        };
        self.station_state = SavedState::Playing;
        self.spinner_frame = 0;
        // the buffer of the old station is of no interest now; the new one is shown when it
        // exists
        self.session = None;
        self.buffer = None;
        self.track = None;
    }

    /// Whether what the renderer has loaded is not ours: another input (an optical one, say) or
    /// an address that is neither a station of the playlist nor the stream of this program.
    pub(super) fn is_foreign(&self, playing: &Playing) -> bool {
        let Some(uri) = playing.uri.as_deref().filter(|u| !u.is_empty()) else {
            return false;
        };
        if playing.state == TransportState::NoMediaPresent {
            return false;
        }
        let ours = playlist::find_by_url(&self.list.stations, uri).is_some()
            || url::Url::parse(uri)
                .is_ok_and(|u| u.path() == streamer_core::stream::wavrelay::STREAM_PATH);
        !ours
    }

    /// Starts the station that was started last, now that the renderer's state is known: unless
    /// the renderer is playing (it is not interrupted), or has something else of its own loaded
    /// (another input, another stream: it is left alone), or the station is not in the playlist
    /// any more.
    pub(super) fn autostart(
        &mut self,
        url: &str,
        state: SavedState,
        playing: &Playing,
    ) -> Vec<Command> {
        let busy = playing.state.is_busy() || self.is_foreign(playing);
        let Some(index) = self.list.stations.iter().position(|s| s.url == url) else {
            return Vec::new();
        };
        let station = self.list.stations[index].clone();
        if busy || matches!(self.playback, Playback::Starting { .. }) {
            self.info(format!(
                "Not starting {}: the renderer is on something else",
                station.name
            ));
            return Vec::new();
        }
        // the list shows it, and the filter must not hide it
        self.list.select_index(index);
        match state {
            SavedState::Playing => {
                self.begin_loading(&station);
                vec![Command::AutoPlay(station)]
            }
            SavedState::Paused => {
                // the renderer is not touched: it would have to play the station to pause it
                self.playback = Playback::Held(station.url.clone());
                self.station_state = SavedState::Paused;
                self.info(format!("{} is paused: press p to play it", station.name));
                Vec::new()
            }
            SavedState::Stopped => {
                self.station_state = SavedState::Stopped;
                Vec::new()
            }
        }
    }
}

#[cfg(test)]
impl App {
    /// For the tests of the screen: a station was just asked for.
    pub fn set_starting(&mut self, name: &str) {
        self.playback = Playback::Starting {
            name: name.to_string(),
            loading: None,
        };
    }

    /// For the tests of the screen: a paused station is being resumed.
    pub fn set_resuming(&mut self) {
        self.playback = Playback::Resuming;
    }

    /// For the tests of the screen: this station loads behind the one that plays.
    pub fn set_incoming(&mut self, incoming: Incoming) {
        self.playback = Playback::Switching(Switch {
            incoming,
            asked: std::time::Instant::now(),
            handover: None,
        });
    }

    /// For the tests of the screen: the stream has gone over, and the new station is heard in
    /// `wait`.
    pub fn set_handover_in(&mut self, wait: std::time::Duration) {
        if let Playback::Switching(switch) = &mut self.playback {
            switch.handover = Some(Handover {
                at: std::time::Instant::now() + wait,
                station: String::new(),
                station_url: String::new(),
            });
        }
    }

    /// For the tests of the screen: nothing is being started.
    pub fn clear_playback(&mut self) {
        self.playback = Playback::Idle;
    }
}
