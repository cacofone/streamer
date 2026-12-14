//! Starting stations on the renderer: what is being started, the station that loads behind the
//! one that plays, and the hand-over to it.

use std::sync::Arc;

use crate::config::SavedState;
use crate::playlist::{self, Station};
use crate::session::PcmSession;
use crate::stream::TrackInfo;
use crate::stream::live::{Live, LiveStatus};
use crate::upnp::TransportState;

use super::{Command, Event, Player, Playing};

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
    /// The station that loads.
    pub incoming: Incoming,
    /// When the station was asked for.
    pub asked: std::time::Instant,
    /// Set once the stream has gone over: the station that is still heard until then is the one
    /// shown.
    pub handover: Option<Handover>,
}

/// What this program is doing to start a station on the renderer. Only one of these is true at a
/// time, so a front end can never show two of them at once.
#[derive(Default)]
pub enum Playback {
    /// Nothing is being started; what plays is what the renderer says.
    #[default]
    Idle,
    /// The station that was paused when the program was left last (its address): it is shown as
    /// paused, and a resume starts it, but nothing has been sent to the renderer.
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
pub enum Already {
    /// It is being started.
    Starting,
    /// It is being resumed.
    Resuming,
    /// It plays.
    Playing,
}

impl Player {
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
        self.clear_hold();
        self.marks.down.remove(&station_url);
        self.last_started = Some(station_url);
        self.stream.session = Some(session);
        self.emit(Event::Playing {
            station: station.to_string(),
        });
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
        self.clear_hold();
        self.marks.down.remove(&station_url);
        self.last_started = Some(station_url);
        tracing::debug!(
            trigger,
            since_enter = ?asked.map(|t| t.elapsed()),
            "player: the new station is shown"
        );
        self.emit(Event::Playing {
            station: station.to_string(),
        });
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
        self.refresh.wanted = true;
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
        if let Some(song) = self.stream.track.as_ref().filter(|t| !t.is_empty()) {
            return Some(song);
        }
        if self.stream.session.is_some() {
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
    pub(crate) fn is_switching(&self) -> bool {
        matches!(self.playback, Playback::Switching(_))
    }

    /// Whether a station is loading behind the one that plays, and the stream has not gone over
    /// to it yet.
    pub fn is_tuning(&self) -> bool {
        matches!(&self.playback, Playback::Switching(switch) if switch.handover.is_none())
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

    /// Whether something is loading: a station asked for, a paused one resumed, or a loading
    /// state reported by the renderer.
    pub fn is_loading(&self) -> bool {
        matches!(
            self.playback,
            Playback::Starting { .. } | Playback::Resuming
        ) || self
            .playing
            .as_ref()
            .is_some_and(|p| p.state.is_transitioning())
    }

    /// Starts a station: from now on until it plays, it is shown as loading.
    pub(super) fn start(&mut self, station: Station) -> Command {
        self.picked = None;
        self.clear_hold();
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
            self.emit(Event::Loading {
                station: station.name.clone(),
            });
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
        // the buffer of the old station is of no interest now; the new one is shown when it
        // exists
        self.stream.session = None;
        self.stream.buffer = None;
        self.stream.track = None;
    }

    /// Whether what the renderer has loaded is not ours: another input (an optical one, say) or
    /// an address that is neither a station of the playlist nor the stream of this program.
    /// What the active speaker plays when it is not a stream of this program (B7, K4): its
    /// title, or else its address.
    pub fn foreign_playing(&self) -> Option<String> {
        let playing = self.playing.as_ref()?;
        if !self.is_foreign(playing) {
            return None;
        }
        playing
            .title
            .clone()
            .filter(|t| !t.is_empty())
            .or_else(|| playing.uri.clone())
    }

    pub(super) fn is_foreign(&self, playing: &Playing) -> bool {
        let Some(uri) = playing.uri.as_deref().filter(|u| !u.is_empty()) else {
            return false;
        };
        if playing.state == TransportState::NoMediaPresent {
            return false;
        }
        let ours = playlist::find_by_url(&self.stations, uri).is_some()
            || url::Url::parse(uri).is_ok_and(|u| u.path() == crate::stream::wavrelay::STREAM_PATH);
        !ours
    }

    /// Whether the renderer holds the stream of this program from before: this program was started
    /// again while a station played, and the speaker still has the address of a stream that nobody
    /// serves any more. It is not playing, whatever it says, and it cannot be resumed.
    pub(super) fn is_stale_relay(&self, playing: &Playing) -> bool {
        // a stream that is being started, or is played by this program now, is not stale
        if self.stream.session.is_some()
            || !matches!(self.playback, Playback::Idle | Playback::Held(_))
        {
            return false;
        }
        let Some(uri) = playing
            .uri
            .as_deref()
            .and_then(|uri| url::Url::parse(uri).ok())
        else {
            return false;
        };
        // only a stream at an address of this computer is ours: another computer may run a
        // program like this one, and what it plays is left alone
        // a card of this computer is reached in memory: its address is a pipe, which nobody
        // serves once the stream that had it is gone (the speaker was left for another one)
        let is_pipe = uri.scheme() == "pipe" && uri.host_str() == Some("local");
        uri.path() == crate::stream::wavrelay::STREAM_PATH
            && (is_pipe || uri.host_str().is_some_and(is_address_of_this_computer))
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
        let Some(index) = self.stations.iter().position(|s| s.url == url) else {
            return Vec::new();
        };
        let station = self.stations[index].clone();
        if busy || matches!(self.playback, Playback::Starting { .. }) {
            self.emit(Event::NotStarted {
                station: station.name,
            });
            return Vec::new();
        }
        // the list shows it, and a filter must not hide it
        self.emit(Event::Selected { index });
        match state {
            SavedState::Playing => {
                self.begin_loading(&station);
                vec![Command::AutoPlay(station)]
            }
            SavedState::Paused => {
                // the renderer is not touched: it would have to play the station to pause it
                self.playback = Playback::Held(station.url.clone());
                self.station_state = SavedState::Paused;
                self.emit(Event::Held {
                    station: station.name,
                });
                Vec::new()
            }
            SavedState::Stopped => {
                self.station_state = SavedState::Stopped;
                Vec::new()
            }
        }
    }
}

/// Whether this is one of the addresses of this computer.
fn is_address_of_this_computer(host: &str) -> bool {
    let Ok(address) = host.parse::<std::net::IpAddr>() else {
        return false;
    };
    if_addrs::get_if_addrs().is_ok_and(|interfaces| interfaces.iter().any(|i| i.ip() == address))
}
