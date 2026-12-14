//! The answers of the commands, and what the player does with each.

use std::sync::Arc;

use crate::check::Checked;
use crate::config::SavedState;
use crate::playlist::Quality;
use crate::renderer::Renderer;
use crate::session::PcmSession;
use crate::stream::TrackInfo;
use crate::stream::live::Live;
use crate::upnp::TransportState;

use super::{Command, Event, Fault, Handover, Playback, Player, Search};

/// An answer to a [`Command`].
// The messages are sent one at a time over a channel: a smaller variant costs no more than a
// state of the renderer, which is the largest.
#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub enum Msg {
    /// The renderers found.
    Scanned(Result<Vec<Renderer>, String>),
    /// The renderer that was used last, found at its saved address; or why it was not.
    Connected(Result<Box<Renderer>, String>),
    /// The state of the renderer with this uuid.
    Status {
        /// The renderer's uuid.
        uuid: String,
        /// What it is doing, or why that could not be read.
        result: Result<Playing, String>,
    },
    /// A station is being fetched and its buffer is filling. Sent while it is still loading,
    /// so that the buffer can be shown from the first moment.
    Loading(Arc<Live>),
    /// A station started playing on a renderer, in a new session. The session must be kept
    /// while it plays: it holds the stream the renderer gets its audio from.
    Playing {
        /// The name of the station.
        station: String,
        /// The stream the renderer plays.
        session: Arc<PcmSession>,
        /// The address of the station, in the playlist.
        station_url: String,
    },
    /// A station was given to the renderer as it is: it fetches the stream itself, and there is
    /// no session, no buffer of ours and no lag to wait for.
    PlayingDirect {
        /// The name of the station.
        station: String,
        /// The address of the station, in the playlist.
        station_url: String,
    },
    /// The stream went over to another station. The renderer still plays what it holds of the
    /// old one until `heard_at`.
    Switched {
        /// The name of the station.
        station: String,
        /// The address of the station, in the playlist.
        station_url: String,
        /// When the new station is heard.
        heard_at: std::time::Instant,
        /// How long the renderer plays behind the stream, as it was used for `heard_at`.
        lag: std::time::Duration,
        /// How many readings of the renderer's position that stands on; none is a guess.
        lag_samples: usize,
    },
    /// Playback was stopped.
    Stopped,
    /// A check is under way: this many of the streams are done.
    CheckProgress {
        /// How many are done.
        done: usize,
        /// Of how many.
        total: usize,
    },
    /// A check is done.
    Checked {
        /// The playlist attributes found for each stream URL.
        updates: Vec<(String, Vec<(String, String)>)>,
        /// How many streams could be read.
        ok: usize,
        /// How many could not.
        failed: usize,
        /// What was found, when a single station was checked: its quality, what it is, and
        /// whether it names its songs, with the song that it said as an example.
        detail: Option<Checked>,
        /// Whether the playlist was changed, or why it could not be written.
        saved: Result<bool, String>,
    },
    /// A check could not even start.
    CheckFailed(String),
    /// A command worked.
    Done(Done),
    /// A start of this station did not work, and is tried again while the command still runs
    /// (the renderer may have been asleep).
    Retrying {
        /// The name of the station.
        station: String,
    },
    /// The renderer would not play the best format, and the station is started again at
    /// 16-bit/44.1 kHz.
    LowerQuality {
        /// The name of the station.
        station: String,
    },
    /// A start behind a station that plays failed: that one plays on.
    SwitchFailed {
        /// The name of the station that was asked for.
        station: String,
        /// Why.
        failure: SwitchFailure,
    },
    /// A start failed: who is at fault is known (R17).
    StartFailed {
        /// The name of the station that was asked for.
        station: String,
        /// Who is at fault.
        fault: StartFault,
        /// Why, in words.
        error: String,
    },
    /// A command failed.
    Failed(Failure),
    /// The stream could not be moved to the speaker (B4b).
    MoveFailed {
        /// Which side failed.
        fault: Fault,
        /// Why.
        error: String,
    },
}

/// What a command that worked has done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Done {
    /// The renderer paused.
    Paused,
    /// A paused station plays again.
    Resumed,
    /// The volume is now this.
    Volume(u8),
    /// The renderer is muted (`true`) or not.
    Muted(bool),
}

/// What the renderer was asked to do when it failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Start a station, or resume one.
    Play,
    /// Pause.
    Pause,
    /// Stop.
    Stop,
    /// Change the volume.
    Volume,
    /// Mute or unmute.
    Mute,
}

/// Why a command failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The renderer has no volume control.
    NoVolumeControl,
    /// The renderer, the network or the station said no.
    Failed {
        /// What it was asked to do.
        action: Action,
        /// What it said.
        error: String,
    },
    /// A command that has nothing to do with the renderer got to it.
    Unexpected,
}

/// Who is at fault when a station could not be started (R17).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartFault {
    /// The station did not answer or stopped (E1): a station failure.
    Station,
    /// The speaker did not answer (E3): a speaker failure.
    Speaker,
    /// The speaker works but refuses this stream (E2): nothing is cleared.
    Stream,
}

/// Why a station could not be switched to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchFailure {
    /// The stream of the station did not fill: nothing was touched, and what played goes on.
    Station(String),
    /// The renderer or the network said no.
    Renderer(String),
}

/// What the active renderer is doing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Playing {
    /// What the renderer's transport is doing.
    pub state: TransportState,
    /// The name of the station, or the title the renderer reports.
    pub title: Option<String>,
    /// The stream URL, as the renderer reports it.
    pub uri: Option<String>,
    /// The song, as the renderer reports it: for a stream that goes straight to the renderer,
    /// which reads what the station says itself. A relayed stream's song is [`Player::track`].
    pub track: Option<TrackInfo>,
    /// The address (in the playlist) of the station that is loaded, when it is one of them.
    pub station_url: Option<String>,
    /// The audio quality from the playlist, such as `24-bit/192 kHz | ~5580 kbps`.
    pub quality: Option<Quality>,
    /// What the stream is, from the playlist: `Ogg FLAC`, `FLAC`, ...
    pub container: Option<String>,
    /// Time into the track.
    pub position: Option<String>,
    /// Length of the track; none for a live stream.
    pub duration: Option<String>,
    /// Volume 0 to 100, if the renderer has volume control.
    pub volume: Option<u8>,
    /// Whether it is muted.
    pub muted: Option<bool>,
}

impl Player {
    /// Handles an answer and returns what to do next.
    pub fn on_msg(&mut self, msg: Msg) -> Vec<Command> {
        if matches!(msg, Msg::Status { .. }) {
            self.refresh.in_flight = false;
        }
        match msg {
            Msg::Scanned(result) => self.on_scanned(result),
            Msg::Connected(result) => self.on_connected(result),
            Msg::Status { uuid, result } => self.on_status(&uuid, result),
            Msg::Loading(live) => {
                self.on_loading(live);
                Vec::new()
            }
            Msg::CheckProgress { done, total } => {
                self.checking = Some((done, total));
                Vec::new()
            }
            Msg::Checked {
                updates,
                ok,
                failed,
                detail,
                saved,
            } => self.on_checked(&updates, ok, failed, detail, saved),
            Msg::CheckFailed(error) => {
                self.checking = None;
                self.emit(Event::CheckFailed(error));
                Vec::new()
            }
            Msg::Playing {
                station,
                session,
                station_url,
            } => {
                self.stream.direct = false;
                self.apply_started(&station, session, station_url)
            }
            Msg::PlayingDirect {
                station,
                station_url,
            } => {
                // whatever stream of ours there was is not needed any more
                self.stream.session = None;
                self.stream.direct = true;
                self.apply_switched(&station, station_url, "direct")
            }
            Msg::Switched {
                station,
                station_url,
                heard_at,
                lag,
                lag_samples,
            } => {
                tracing::debug!(
                    ?lag,
                    lag_samples,
                    "player: the stream went over to the new station"
                );
                self.on_switched(station, station_url, heard_at)
            }
            Msg::Stopped => self.on_stopped(),
            Msg::Retrying { station } => {
                self.emit(Event::Retrying { station });
                Vec::new()
            }
            Msg::LowerQuality { station } => {
                self.emit(Event::LowerQuality { station });
                Vec::new()
            }
            Msg::SwitchFailed { station, failure } => {
                // the new station did not come: what played goes on, and its buffer stays
                if matches!(self.playback, Playback::Switching(_)) {
                    self.playback = Playback::Idle;
                }
                if self.switches.failure_lines
                    && matches!(failure, SwitchFailure::Station(_))
                    && let Some(url) = self
                        .stations
                        .iter()
                        .find(|s| s.name == station)
                        .map(|s| s.url.clone())
                {
                    self.marks.down.insert(url);
                }
                self.emit(Event::SwitchFailed { station, failure });
                Vec::new()
            }
            Msg::MoveFailed { fault, error } => self.on_move_failed(fault, error),
            Msg::Done(done) => {
                if matches!(self.playback, Playback::Resuming) {
                    self.playback = Playback::Idle;
                    if done == Done::Resumed && self.switches.fifo_pause {
                        self.clear_hold();
                        self.station_state = SavedState::Playing;
                    }
                }
                self.emit(Event::Done(done));
                vec![Command::Refresh]
            }
            Msg::StartFailed {
                station,
                fault,
                error,
            } => self.on_start_failed(station, fault, error),
            Msg::Failed(failure) => {
                // a station that was starting and failed has no buffer any more
                if matches!(
                    self.playback,
                    Playback::Starting { .. } | Playback::Resuming
                ) {
                    self.playback = Playback::Idle;
                }
                // a speaker that refuses the volume while it is stopped locks its controls (V2)
                if self.switches.failure_lines
                    && matches!(
                        failure,
                        Failure::Failed {
                            action: Action::Volume | Action::Mute,
                            ..
                        }
                    )
                    && !self.is_playing()
                    && let Some(renderer) = self.active_renderer()
                {
                    let speaker = renderer.name.clone();
                    self.marks.volume_locked.insert(renderer.uuid.clone());
                    self.emit(Event::VolumeLocked { speaker });
                    return Vec::new();
                }
                self.emit(Event::Failed(failure));
                Vec::new()
            }
        }
    }

    /// The renderers that a search found, or why it found none.
    fn on_scanned(&mut self, result: Result<Vec<Renderer>, String>) -> Vec<Command> {
        let merging = self.search == Search::Merging;
        match result {
            Ok(found) if merging => {
                // the renderer in use was reached directly: the others are added to the list
                self.search = Search::Idle;
                let active = self.active_renderer().map(|r| r.uuid.clone());
                for renderer in found {
                    match self.renderers.iter().position(|r| r.uuid == renderer.uuid) {
                        None => self.renderers.push(renderer),
                        // a renderer that has another address now is known by the new one; the
                        // one in use is left as it is
                        Some(i) if active.as_deref() != Some(renderer.uuid.as_str()) => {
                            self.renderers[i] = renderer;
                        }
                        Some(_) => {}
                    }
                }
            }
            Err(error) if merging => {
                // nothing is wrong with the renderer in use: the list is what it was
                self.search = Search::Idle;
                tracing::debug!(%error, "player: the search for other renderers failed");
            }
            Ok(renderers) => {
                self.search = Search::Idle;
                let keep = self.active_renderer().map(|r| r.uuid.clone());
                self.renderers = if self.switches.failure_lines {
                    self.keep_the_missing(renderers)
                } else {
                    renderers
                };
                self.active =
                    keep.and_then(|uuid| self.renderers.iter().position(|r| r.uuid == uuid));
                if self.active.is_none() {
                    self.playing = None;
                    self.active = self.choose_without_asking();
                }
                if self.renderers.is_empty() {
                    self.emit(Event::NoRenderers);
                    return Vec::new();
                }
                match self.active {
                    Some(_) => return vec![Command::Refresh],
                    None => self.emit(Event::ChooseRenderer),
                }
            }
            Err(error) => {
                self.search = Search::Idle;
                self.emit(Event::SearchFailed(error));
            }
        }
        Vec::new()
    }

    /// The result of a search, with the speakers of the list that it did not find kept in place
    /// (K7): one that is missing for `GONE` is marked *Not found*, and the mark goes when it
    /// answers again.
    fn keep_the_missing(&mut self, found: Vec<Renderer>) -> Vec<Renderer> {
        let mut list = found;
        for renderer in &list {
            self.marks.not_found.remove(&renderer.uuid);
            self.marks.missing_since.remove(&renderer.uuid);
        }
        for renderer in std::mem::take(&mut self.renderers) {
            if list.iter().any(|f| f.uuid == renderer.uuid) {
                continue;
            }
            let since = *self
                .marks
                .missing_since
                .entry(renderer.uuid.clone())
                .or_insert_with(std::time::Instant::now);
            if since.elapsed() >= self.limits.gone {
                self.marks.not_found.insert(renderer.uuid.clone());
            }
            list.push(renderer);
        }
        list
    }

    /// The saved renderer, found at its saved address, or why it was not.
    fn on_connected(&mut self, result: Result<Box<Renderer>, String>) -> Vec<Command> {
        match result {
            // a late answer does not take the place of a speaker that is active meanwhile (S2e)
            Ok(_) if self.active.is_some() && !matches!(self.search, Search::Connecting(_)) => {
                Vec::new()
            }
            Ok(renderer) => {
                self.renderers = vec![*renderer];
                self.active = Some(0);
                // the others are looked for meanwhile, so that the list is whole when it is opened
                self.search = Search::Merging;
                self.refresh.last_scan = std::time::Instant::now();
                vec![Command::Refresh, Command::Scan]
            }
            Err(error) => {
                // not there (it is off, or has another address): search for it like for any
                let name = match std::mem::replace(&mut self.search, Search::Scanning) {
                    Search::Connecting(name) => name,
                    _ => String::new(),
                };
                tracing::debug!(%error, "the saved renderer was not found at its address");
                self.emit(Event::SavedRendererMissing { name });
                vec![Command::Scan]
            }
        }
    }

    /// What the renderer with this uuid is doing.
    fn on_status(&mut self, uuid: &str, result: Result<Playing, String>) -> Vec<Command> {
        // an answer from a renderer that is no longer active is dropped
        if !self.active_renderer().is_some_and(|r| r.uuid == uuid) {
            return Vec::new();
        }
        match result {
            Ok(playing) if self.is_switching() && self.playing.is_some() => {
                self.on_status_while_switching(&playing);
                Vec::new()
            }
            Ok(playing) => {
                self.pending_load = None;
                self.on_status_read(playing)
            }
            Err(error) if self.pending_load.is_some() => self.on_load_failed(error),
            Err(error) => {
                self.on_read_failed();
                self.emit(Event::ReadFailed(error));
                Vec::new()
            }
        }
    }

    /// A station is loading behind the one that plays: what is shown stays as it is, except for
    /// the volume, which can be changed.
    fn on_status_while_switching(&mut self, playing: &Playing) {
        if let Some(shown) = self.playing.as_mut() {
            shown.volume = playing.volume;
            shown.muted = playing.muted;
        }
        // a renderer that has stopped is not hidden by what is shown meanwhile; it is told on every
        // read, and a front end that shows it already leaves it as it is
        // not for a speaker that plays a station by itself (Direct): the start of the next one
        // stops it, which is no reason to warn
        if playing.state.is_idle() && !self.stream.direct {
            self.emit(Event::IdleWhileLoading(playing.state.clone()));
        }
    }

    /// The state of the renderer, as it is shown.
    fn on_status_read(&mut self, mut playing: Playing) -> Vec<Command> {
        // Every station goes through the same stream, so the renderer reports the same address
        // whatever is heard. The station that is heard is the one this program put in the stream.
        if self.stream.session.is_some()
            && let Some(station) = self
                .last_started
                .as_deref()
                .and_then(|url| self.stations.iter().find(|s| s.url == url))
        {
            playing.title = Some(station.name.clone());
            playing.quality = Some(station.quality()).filter(|q| !q.is_empty());
            playing.container = station.container.clone();
            playing.station_url = Some(station.url.clone());
        }
        if self.switches.fifo_pause {
            self.hold.read_failing_since = None;
            self.detect_unfed(&playing);
        }
        // a speaker that plays allows the volume again (V2)
        if playing.state.is_playing()
            && let Some(uuid) = self.active_renderer().map(|r| r.uuid.clone())
        {
            self.marks.volume_locked.remove(&uuid);
        }
        // This program was started again while a station played: the speaker holds the address of
        // the old stream, which nobody serves. That is a stop, not a station that plays, so it
        // does not stand in the way of the start below, and a press of play starts the station
        // again instead of asking the speaker to resume what is gone.
        if self.is_stale_relay(&playing) {
            playing.state = TransportState::Stopped;
            self.station_state = SavedState::Stopped;
        }
        // the first time the renderer is heard from: start the station that was started last
        let first = self.saved.autostart.take();
        let commands = first
            .map(|(url, state)| self.autostart(&url, state, &playing))
            .unwrap_or_default();
        self.note_station_state(&playing);
        if self.switches.fifo_pause && self.hold.pause.is_some() {
            self.show_pause(&mut playing);
        }
        self.playing = Some(playing);
        // a station that was left paused is shown as paused
        if let (Playback::Held(url), Some(playing)) = (&self.playback, &mut self.playing) {
            playing.state = TransportState::Paused;
            playing.station_url = Some(url.clone());
        }
        commands
    }

    /// The buffer of a station that starts loading.
    fn on_loading(&mut self, live: Arc<Live>) {
        match &mut self.playback {
            // the buffer of the station that is loading behind the one that plays
            Playback::Switching(switch) => switch.incoming.live = Some(live),
            Playback::Starting { loading, .. } => *loading = Some(live),
            // a station that was given up meanwhile: its buffer is of no interest
            _ => {}
        }
    }

    /// A check is done: what it found goes into the stations.
    fn on_checked(
        &mut self,
        updates: &[(String, Vec<(String, String)>)],
        ok: usize,
        failed: usize,
        detail: Option<Checked>,
        saved: Result<bool, String>,
    ) -> Vec<Command> {
        self.checking = None;
        for (url, attributes) in updates {
            if let Some(station) = self.stations.iter_mut().find(|s| &s.url == url) {
                crate::check::apply(station, attributes);
            }
        }
        self.emit(Event::Checked {
            ok,
            failed,
            detail: detail.map(Box::new),
            saved,
        });
        vec![Command::Refresh]
    }

    /// The stream went over to the station that loaded behind the one that played.
    fn on_switched(
        &mut self,
        station: String,
        station_url: String,
        heard_at: std::time::Instant,
    ) -> Vec<Command> {
        // the renderer plays what it holds of the old station first: until then the station that
        // is heard is the one shown
        if heard_at > std::time::Instant::now()
            && let Playback::Switching(switch) = &mut self.playback
        {
            let event = Event::Playing {
                station: station.clone(),
            };
            switch.handover = Some(Handover {
                at: heard_at,
                station,
                station_url,
            });
            self.emit(event);
            return Vec::new();
        }
        self.apply_switched(&station, station_url, "immediate")
    }

    /// Playback was stopped.
    fn on_stopped(&mut self) -> Vec<Command> {
        if let Playback::Held(url) = std::mem::take(&mut self.playback) {
            self.last_started = Some(url);
        }
        self.station_state = SavedState::Stopped;
        self.stream.session = None;
        if self.switches.fifo_pause {
            self.clear_hold();
        }
        self.emit(Event::Stopped);
        vec![Command::Refresh]
    }
}
