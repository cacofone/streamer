//! What the page shows, as JSON: read from the player, with nothing decided here. The page draws
//! it as it is.

use serde::Serialize;
use streamer_core::formats::Quality;
use streamer_core::player::{Incoming, PauseAction, PauseReason, Player, Search, SignalPath};
use streamer_core::playlist::Station;
use streamer_core::stream::live::LiveStatus;
use streamer_core::stream::pcm::OutputFormat;
use streamer_core::upnp::TransportState;

/// Where the page asks for a logo: this server, never the site the playlist names.
fn local_logo(url: &str) -> String {
    format!("/logos/{}", streamer_core::logos::file_name(url))
}

/// Everything the page shows, but the stations (see [`StationRow`]), which change only when a
/// check records something: `stations_rev` says when to fetch them again.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub(crate) struct View {
    /// The renderers that were found.
    pub renderers: Vec<RendererRow>,
    /// The formats a speaker can be limited to, best first, such as `24-bit / 192 kHz`. The page
    /// sends the place in this list.
    pub formats: Vec<String>,
    /// Where the search for renderers is: `connecting`, `scanning`, `merging` or `idle`.
    pub search: &'static str,
    /// The renderer that is waited for at its saved address, while `search` is `connecting`.
    pub connecting_to: Option<String>,
    /// What plays, or is being started.
    pub now: Now,
    /// The address of the station that plays, for the list to mark it.
    pub playing_url: Option<String>,
    /// The address of the station that was picked and not started, for the list to mark it.
    pub picked_url: Option<String>,
    /// The addresses of the stations that did not answer when they were played: the list marks
    /// them *down*.
    pub down_urls: Vec<String>,
    /// A check that is running: how many are done, of how many.
    pub checking: Option<(usize, usize)>,
    /// Goes up whenever the stations change.
    pub stations_rev: u64,
    /// The name of this computer, when it can be told: the page shows it instead of the address.
    pub host: Option<String>,
    /// The last message, if any.
    pub notice: Option<Notice>,
    /// A station that the player made the current one by itself: the list scrolls to it.
    pub selected: Option<Cue>,
    /// Stations that were removed from the list for good: the page clears its selection if it
    /// is one of them (A8).
    pub removed: Option<Removed>,
}

/// A renderer of the list.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct RendererRow {
    /// Its index, to choose it by.
    pub index: usize,
    pub name: String,
    pub model: Option<String>,
    pub address: String,
    /// A sound card of this computer: no address, and always played through the relay.
    pub local: bool,
    /// Whether it is the one in use.
    pub active: bool,
    /// `relay` or `direct`.
    pub playback: &'static str,
    /// The place in `View::formats` of the fixed quality that was chosen; none is Auto.
    pub quality: Option<usize>,
    /// The places in `View::formats` that it can be given: all for a speaker, and for a sound
    /// card of this computer only the formats the card has.
    pub offered: Vec<usize>,
    /// The best format it was found to take, when that is less than what is sent otherwise, such as
    /// `24-bit / 48 kHz`. It is found out when the renderer plays less than it was sent, and kept.
    pub learned: Option<String>,
    /// It did not answer for a while, or failed: it stays in the list, marked, until it answers.
    pub not_found: bool,
}

/// The top of the page: the renderer's state, the station, the meters.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub(crate) struct Now {
    /// What the first line says: `loading`, `resuming`, `state` (the renderer's state, in
    /// `state`), `reading` (the state is not known yet) or `none` (no renderer).
    pub phase: &'static str,
    /// The renderer's state: `playing`, `paused`, `stopped`, `loading`, `idle` or its own word.
    pub state: Option<String>,
    /// The station, or what the renderer says it plays.
    pub title: Option<String>,
    /// The audio format, from the playlist: `24-bit/192 kHz`.
    pub quality: Option<String>,
    /// What the stream is, from the playlist: `Ogg FLAC`, ...
    pub container: Option<String>,
    /// What is sent to the renderer, when it goes through this computer.
    pub sent: Option<Sent>,
    /// What happens to the audio between the station and the speaker, when it is known.
    pub path: Option<Path>,
    /// The address of the station.
    pub stream: Option<String>,
    /// The station's logo, from the playlist.
    pub logo: Option<String>,
    /// The song: its title line, and what else is known about it.
    pub track: Option<Track>,
    pub volume: Option<u8>,
    pub muted: bool,
    /// How full the buffer is, in percent.
    pub buffer: Option<u8>,
    /// How full the buffer is of what it can hold, in percent: what the bar shows.
    pub fullness: Option<u8>,
    /// The station that loads behind the one that plays.
    pub next: Option<Next>,
    /// What the pause button does: `pause` or `resume`.
    pub pause_action: &'static str,
    /// The speaker does not allow volume changes while it is stopped: the controls are greyed out,
    /// still showing the volume it is locked on (V2).
    pub volume_locked: bool,
    /// The buffer is used up while it plays: the speaker waits for audio, and the page says
    /// *Buffering* until there is enough again (P9).
    pub starved: bool,
    /// The station has stopped sending while it plays and is being reconnected (P8): the page
    /// says *Reconnecting*.
    pub reconnecting: bool,
    /// Why the state is Paused, when it is not only the user's pause (R13): the line under the
    /// station, such as `Stopped on the speaker`.
    pub paused_because: Option<String>,
}

/// What is sent to the renderer.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Sent {
    /// The resolution: `24-bit / 192 kHz`.
    pub resolution: String,
    /// Whether it is the resolution that the station has, so that the page says it only once.
    pub same: bool,
}

/// What happens to the audio between the station and the speaker.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Path {
    /// `direct` (the speaker fetches the stream itself), `bit-perfect` or `converted`.
    pub kind: &'static str,
    /// For `converted`, what changed: `rate`, `depth` or `rate and depth`.
    pub detail: Option<&'static str>,
}

/// A song.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Track {
    pub headline: Option<String>,
    pub details: Option<String>,
}

/// The station that loads behind the one that plays.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Next {
    pub name: String,
    /// How full its buffer is, in percent.
    pub buffer: u8,
    /// Seconds until it is heard, once the stream has gone over to it.
    pub plays_in: Option<u64>,
}

/// A message.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Notice {
    /// Goes up with every message, so that the same words twice are two messages.
    pub id: u64,
    pub text: String,
    pub error: bool,
    /// Whether the page shows what it says somewhere else already.
    pub echo: bool,
    /// The interface that pressed, for a notice about a press: only that one shows it. A failure
    /// is for every interface (`None`).
    pub to: Option<String>,
}

/// Stations that are gone from the list, once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Removed {
    pub id: u64,
    pub urls: Vec<String>,
}

/// Something for the page to do once, such as scrolling to a station.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub(crate) struct Cue {
    pub id: u64,
    pub index: usize,
}

/// What the page has besides the player's own state: the last message, the last station selected
/// by the player, and how often the stations changed.
#[derive(Debug, Clone, Default)]
pub(crate) struct Extras {
    pub notice: Option<Notice>,
    pub selected: Option<Cue>,
    pub removed: Option<Removed>,
    pub stations_rev: u64,
}

/// The name of this computer (`living-room-pi`), read once. `None` when it is not known, empty,
/// or only `localhost`.
fn machine_name() -> Option<String> {
    static NAME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        let from_env = ["HOSTNAME", "COMPUTERNAME"]
            .iter()
            .find_map(|key| std::env::var(key).ok());
        let from_file = || {
            ["/proc/sys/kernel/hostname", "/etc/hostname"]
                .iter()
                .find_map(|path| std::fs::read_to_string(path).ok())
        };
        let from_command = || {
            let out = std::process::Command::new("hostname").output().ok()?;
            String::from_utf8(out.stdout).ok()
        };
        let name = from_env.or_else(from_file).or_else(from_command)?;
        let name = name.trim().split('.').next().unwrap_or("").to_string();
        (!name.is_empty() && !name.eq_ignore_ascii_case("localhost")).then_some(name)
    })
    .clone()
}

impl View {
    /// What the page shows of `player`.
    pub(crate) fn of(player: &Player, extras: &Extras) -> View {
        let active = player.active();
        let (search, connecting_to) = match player.search() {
            Search::Connecting(name) => ("connecting", Some(name.clone())),
            Search::Scanning => ("scanning", None),
            Search::Merging => ("merging", None),
            Search::Idle => ("idle", None),
        };
        View {
            formats: OutputFormat::ladder()
                .iter()
                .map(ToString::to_string)
                .collect(),
            renderers: player
                .renderers()
                .iter()
                .enumerate()
                .map(|(index, r)| RendererRow {
                    index,
                    name: r.name.clone(),
                    model: r.model.clone(),
                    address: r.place().unwrap_or_default().to_string(),
                    local: r.is_local(),
                    active: active == Some(index),
                    playback: player.speaker_settings(index).playback.as_str(),
                    quality: match player.speaker_settings(index).quality {
                        Quality::Fixed(format) => {
                            OutputFormat::ladder().iter().position(|f| *f == format)
                        }
                        Quality::Auto => None,
                    },
                    offered: OutputFormat::ladder()
                        .iter()
                        .enumerate()
                        .filter(|(_, f)| r.modes().is_none_or(|modes| modes.contains(f)))
                        .map(|(i, _)| i)
                        .collect(),
                    learned: player.format_limit(index).map(|f| f.to_string()),
                    not_found: player.is_not_found(&r.uuid),
                })
                .collect(),
            search,
            connecting_to,
            now: now(player),
            playing_url: player
                .playing()
                .filter(|p| p.state.is_playing())
                .and_then(|p| p.station_url.clone()),
            picked_url: player.picked_url().map(str::to_string),
            down_urls: player.down_urls(),
            checking: player.checking(),
            stations_rev: extras.stations_rev,
            host: machine_name(),
            notice: extras.notice.clone(),
            selected: extras.selected,
            removed: extras.removed.clone(),
        }
    }
}

fn now(player: &Player) -> Now {
    let mut now = now_of_renderer(player);
    // no station of the renderer is shown: the one that was picked takes its place
    if now.title.is_none()
        && let Some(station) = player.picked_station()
    {
        now.title = Some(station.name.clone());
        now.logo = station.logo.as_deref().map(local_logo);
        now.quality = Some(station.quality().format().to_string()).filter(|q| !q.is_empty());
        now.container = station.container.clone();
    }
    now.paused_because = player.pause_reason().and_then(paused_because);
    // what the speaker plays instead is said (B7, K4)
    if (player.pause_reason().is_none()
        || matches!(player.pause_reason(), Some(PauseReason::SomethingElse)))
        && let Some(what) = player.foreign_playing()
    {
        now.paused_because = Some(format!("The speaker plays something else: {what}"));
    }
    // the station stopped sending while the user's pause holds its buffer (P2a)
    if matches!(player.pause_reason(), Some(PauseReason::User))
        && player
            .session()
            .is_some_and(|session| session.status().silent_for.is_some())
    {
        now.paused_because = Some("Station stopped sending".to_string());
    }
    // paused with no speaker (the speaker is gone, K1, or failed, E3): the station and the buffer
    // are kept, so the player shows them paused
    if player.pause_reason().is_some()
        && matches!(now.phase, "none" | "reading")
        && let Some(station) = player
            .last_started_url()
            .and_then(|url| streamer_core::playlist::find_by_url(player.stations(), url))
    {
        now.phase = "state";
        now.state = Some("paused".to_string());
        now.pause_action = "resume";
        now.title = Some(station.name.clone());
        now.logo = station.logo.as_deref().map(local_logo);
        now.quality = Some(station.quality().format().to_string()).filter(|q| !q.is_empty());
        now.container = station.container.clone();
    }
    now
}

/// The line that says why the stream is paused, when the user did not pause it.
fn paused_because(reason: &PauseReason) -> Option<String> {
    Some(match reason {
        PauseReason::User => return None,
        PauseReason::StoppedOnSpeaker => "Stopped on the speaker".to_string(),
        PauseReason::SomethingElse => "The speaker plays something else".to_string(),
        PauseReason::Refused(why) => format!("The speaker refuses it: {why}"),
        PauseReason::SpeakerFailed(why) => format!("The speaker failed: {why}"),
        PauseReason::Gone(name) => format!("{name} is gone"),
    })
}

/// What the renderer says it plays.
fn now_of_renderer(player: &Player) -> Now {
    // how the stream that is heard is doing, while a station plays
    let heard = player
        .session()
        .filter(|_| player.is_playing())
        .map(|session| session.status());
    let mut now = Now {
        pause_action: match player.pause_action() {
            PauseAction::Pause => "pause",
            PauseAction::Resume => "resume",
        },
        buffer: player.buffer().map(LiveStatus::percent),
        fullness: player.buffer().map(LiveStatus::fullness),
        next: player.incoming().map(|incoming| next(player, incoming)),
        volume_locked: player.volume_locked(),
        starved: heard.as_ref().is_some_and(|s| s.buffered.is_zero()),
        reconnecting: heard.as_ref().is_some_and(|s| s.silent_for.is_some()),
        volume: player.playing().and_then(|p| p.volume),
        muted: player.is_muted(),
        ..Now::default()
    };
    if let Some(name) = player.starting_name() {
        return now_starting(now, player, name);
    }
    let Some(playing) = player.playing() else {
        now.phase = if player.active_renderer().is_some() {
            "reading"
        } else {
            "none"
        };
        return now;
    };
    now_playing(now, player, playing)
}

/// A station was just asked for: the old state is not shown, but what the playlist says about
/// this station is.
fn now_starting(mut now: Now, player: &Player, name: &str) -> Now {
    let station = player.stations().iter().find(|s| s.name == name);
    now.phase = "loading";
    now.title = Some(name.to_string());
    now.logo = station.and_then(|s| s.logo.as_deref()).map(local_logo);
    now.quality = station
        .map(|s| s.quality().format().to_string())
        .filter(|q| !q.is_empty());
    now.container = station.and_then(|s| s.container.clone());
    now
}

/// What the speaker says it plays, and what is known about the station behind it.
fn now_playing(mut now: Now, player: &Player, playing: &streamer_core::player::Playing) -> Now {
    now.phase = if player.is_resuming() {
        "resuming"
    } else if playing.state.is_transitioning() {
        "loading"
    } else {
        "state"
    };
    now.state = Some(state_word(&playing.state));
    // a speaker that is stopped (or has nothing loaded) plays no station, whatever it still
    // holds: the page asks for one, the same for every speaker
    if playing.state.is_idle() {
        return now;
    }
    now.title = playing.title.clone();
    now.quality = playing
        .quality
        .as_ref()
        .map(|q| q.format().to_string())
        .filter(|q| !q.is_empty());
    now.container = playing.container.clone();
    let station = playing
        .station_url
        .as_deref()
        .and_then(|url| streamer_core::playlist::find_by_url(player.stations(), url));
    now.sent = player.session().map(|session| {
        let format = session.format();
        Sent {
            resolution: format.to_string(),
            same: station.is_some_and(|s| {
                s.bit_depth() == Some(u32::from(format.bits))
                    && s.sample_rate() == Some(format.rate)
            }),
        }
    });
    now.path = player.signal_path().map(path_of);
    // the address of the stream the renderer gets never changes and says nothing: the station's
    // own address is the one shown
    now.logo = station.and_then(|s| s.logo.as_deref()).map(local_logo);
    now.stream = if player.session().is_some() {
        playing.station_url.clone()
    } else {
        playing.uri.clone()
    };
    now.track = player.current_track().map(|track| Track {
        headline: track.headline(),
        details: track.details(),
    });
    if now.title.is_none() && player.session().is_none() {
        // it plays or holds something that this program did not start, and that says nothing
        // about itself
        now.title = Some("Another source".to_string());
    }
    now
}

fn path_of(path: SignalPath) -> Path {
    match path {
        SignalPath::Direct => Path {
            kind: "direct",
            detail: None,
        },
        SignalPath::BitPerfect => Path {
            kind: "bit-perfect",
            detail: None,
        },
        SignalPath::Converted { rate, depth } => Path {
            kind: "converted",
            detail: Some(match (rate, depth) {
                (true, true) => "rate and depth",
                (true, false) => "rate",
                _ => "depth",
            }),
        },
    }
}

fn next(player: &Player, incoming: &Incoming) -> Next {
    Next {
        name: incoming.name.clone(),
        buffer: incoming.buffer.as_ref().map_or(0, LiveStatus::percent),
        plays_in: player
            .plays_in()
            .map(|wait| wait.as_secs() + u64::from(wait.subsec_millis() > 0)),
    }
}

/// The word for a transport state, as the page styles it.
fn state_word(state: &TransportState) -> String {
    match state {
        TransportState::Playing => "playing".to_string(),
        TransportState::Paused | TransportState::PausedRecording => "paused".to_string(),
        TransportState::Stopped => "stopped".to_string(),
        TransportState::Transitioning => "loading".to_string(),
        TransportState::NoMediaPresent => "idle".to_string(),
        other => other.as_str().to_lowercase(),
    }
}

/// A station of the list.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct StationRow {
    /// Its index in the playlist, to play it by.
    pub index: usize,
    pub name: String,
    pub url: String,
    pub logo: Option<String>,
    /// The audio format: `24-bit/192 kHz`.
    pub format: String,
    /// The rate: `~5580 kbps`.
    pub rate: String,
    /// What the stream is, or why it could not be checked.
    pub container: String,
    /// Whether the stream names its songs: `yes`, `no` or nothing when that is not known.
    pub songs: Option<String>,
    /// The bit rate in kilobits per second, when the playlist says.
    pub kbps: Option<u32>,
    /// Whether it is better than CD quality.
    pub hi_res: bool,
    /// Its types (`Rock`, `Retro`, ...).
    pub tags: Vec<&'static str>,
}

impl StationRow {
    /// The row of the station with this index.
    pub(crate) fn of(index: usize, station: &Station) -> StationRow {
        let quality = station.quality();
        let container = match (&station.status, &station.container) {
            (Some(status), _) if status != "ok" => {
                status.split(" (").next().unwrap_or(status).to_string()
            }
            (_, Some(container)) => container.clone(),
            _ => String::new(),
        };
        StationRow {
            index,
            name: station.name.clone(),
            url: station.url.clone(),
            logo: station.logo.as_deref().map(local_logo),
            format: quality.format().to_string(),
            rate: quality.bitrate().to_string(),
            container,
            songs: station.track_info.clone(),
            kbps: station.kbps(),
            hi_res: station.is_hi_res(),
            tags: station.tags.clone(),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use streamer_core::player::Playing;

    fn station(name: &str) -> Station {
        Station {
            name: name.to_string(),
            url: format!("http://example.org/{name}"),
            description: Some("24-bit/192 kHz | ~5580 kbps".to_string()),
            ..Station::default()
        }
    }

    #[test]
    fn without_a_renderer_nothing_is_shown_but_that() {
        let player = Player::new(vec![station("Jazz")], None);
        let view = View::of(&player, &Extras::default());
        assert_eq!(view.now.phase, "none");
        assert_eq!(view.search, "scanning");
        assert!(view.renderers.is_empty());
    }

    #[test]
    fn the_reason_of_a_pause_is_a_line_for_the_page_and_the_user_s_pause_has_none() {
        assert_eq!(paused_because(&PauseReason::User), None);
        assert_eq!(
            paused_because(&PauseReason::StoppedOnSpeaker).as_deref(),
            Some("Stopped on the speaker")
        );
        assert_eq!(
            paused_because(&PauseReason::Gone("Kitchen".to_string())).as_deref(),
            Some("Kitchen is gone")
        );
    }

    #[test]
    fn a_station_that_starts_shows_what_the_playlist_says_about_it() {
        let mut player = Player::new(vec![station("Jazz")], None);
        player.set_starting("Jazz");
        let view = View::of(&player, &Extras::default());
        assert_eq!(view.now.phase, "loading");
        assert_eq!(view.now.title.as_deref(), Some("Jazz"));
        assert_eq!(view.now.quality.as_deref(), Some("24-bit/192 kHz"));
    }

    #[test]
    fn a_stopped_speaker_shows_no_station_whatever_it_holds() {
        let mut player = Player::new(vec![station("Jazz")], None);
        *player.playing_mut() = Some(Playing {
            state: TransportState::Stopped,
            title: Some("Jazz".to_string()),
            station_url: Some(station("Jazz").url),
            ..Playing::default()
        });
        let view = View::of(&player, &Extras::default());
        assert_eq!(view.now.phase, "state");
        assert_eq!(view.now.state.as_deref(), Some("stopped"));
        assert_eq!(view.now.title, None);
        assert_eq!(view.now.logo, None);
    }

    #[test]
    fn a_speaker_that_plays_something_unnamed_that_is_not_ours_says_so() {
        let mut player = Player::new(vec![station("Jazz")], None);
        *player.playing_mut() = Some(Playing {
            state: TransportState::Playing,
            ..Playing::default()
        });
        let view = View::of(&player, &Extras::default());
        assert_eq!(view.now.title.as_deref(), Some("Another source"));
    }

    #[test]
    fn the_playing_station_is_marked_and_the_pause_button_pauses() {
        let mut player = Player::new(vec![station("Jazz")], None);
        *player.playing_mut() = Some(Playing {
            state: TransportState::Playing,
            title: Some("Jazz".to_string()),
            station_url: Some(station("Jazz").url),
            volume: Some(35),
            ..Playing::default()
        });
        let view = View::of(&player, &Extras::default());
        assert_eq!(view.now.state.as_deref(), Some("playing"));
        assert_eq!(view.now.pause_action, "pause");
        assert_eq!(view.now.volume, Some(35));
        assert_eq!(view.playing_url, Some(station("Jazz").url));
        // paused: not marked, and the button resumes
        player.playing_mut().as_mut().unwrap().state = TransportState::Paused;
        let view = View::of(&player, &Extras::default());
        assert_eq!(view.playing_url, None);
        assert_eq!(view.now.pause_action, "resume");
    }

    #[test]
    fn a_station_the_speaker_fetches_itself_is_shown_as_direct() {
        let mut player = Player::new(vec![station("Jazz")], None);
        *player.playing_mut() = Some(Playing {
            state: TransportState::Playing,
            station_url: Some(station("Jazz").url),
            ..Playing::default()
        });
        let view = View::of(&player, &Extras::default());
        assert_eq!(view.now.path.as_ref().map(|p| p.kind), Some("direct"));
        assert_eq!(view.now.sent, None);
    }

    #[test]
    fn the_logo_of_the_station_that_plays_is_shown() {
        let mut jazz = station("Jazz");
        jazz.logo = Some("http://example.org/jazz.png".to_string());
        let mut player = Player::new(vec![jazz.clone()], None);
        *player.playing_mut() = Some(Playing {
            state: TransportState::Playing,
            station_url: Some(jazz.url.clone()),
            ..Playing::default()
        });
        let view = View::of(&player, &Extras::default());
        assert_eq!(
            view.now.logo.as_deref(),
            Some(local_logo("http://example.org/jazz.png").as_str())
        );
    }

    #[test]
    fn a_station_row_splits_the_quality_and_says_why_a_check_failed() {
        let mut jazz = station("Jazz");
        jazz.status = Some("unreachable (connection refused)".to_string());
        jazz.container = Some("FLAC".to_string());
        let row = StationRow::of(3, &jazz);
        assert_eq!(
            (row.format.as_str(), row.rate.as_str()),
            ("24-bit/192 kHz", "~5580 kbps")
        );
        assert_eq!(row.container, "unreachable");
        assert_eq!(row.index, 3);
        assert!(row.hi_res);
        assert_eq!(row.kbps, Some(5580));
    }

    pub(crate) fn speaker(name: &str, uuid: &str) -> streamer_core::renderer::Renderer {
        let service = streamer_core::upnp::Service {
            service_type: "urn:schemas-upnp-org:service:AVTransport:1".to_string(),
            kind: streamer_core::upnp::ServiceKind::AVTransport,
            version: 1,
            service_id: String::new(),
            scpd_url: "http://192.0.2.5/scpd".to_string(),
            control_url: "http://192.0.2.5/ctl".to_string(),
            event_sub_url: None,
        };
        streamer_core::renderer::Renderer {
            name: name.to_string(),
            model: Some("Model X".to_string()),
            uuid: uuid.to_string(),
            address: "192.0.2.5".to_string(),
            location: "http://192.0.2.5/desc.xml".to_string(),
            transport: streamer_core::upnp::AvTransport::new(&service, "192.0.2.5").unwrap(),
            volume: None,
            connection: None,
            local: None,
        }
    }

    #[test]
    fn each_speaker_is_a_row_with_what_was_chosen_for_it() {
        use streamer_core::formats::{Playback, Quality};
        let mut player = Player::new(vec![station("Jazz")], None);
        player
            .renderers_mut()
            .extend([speaker("Kitchen", "u1"), speaker("Den", "u2")]);
        *player.active_mut() = Some(1);
        player.set_playback(1, Playback::Direct);
        player.set_quality(1, Quality::Fixed(OutputFormat::ladder()[0]));
        let view = View::of(&player, &Extras::default());
        let [kitchen, den] = view.renderers.as_slice() else {
            panic!("two rows");
        };
        assert_eq!((kitchen.name.as_str(), kitchen.active), ("Kitchen", false));
        assert_eq!(kitchen.model.as_deref(), Some("Model X"));
        assert_eq!(kitchen.quality, None, "Auto is no position");
        assert_eq!((den.name.as_str(), den.active), ("Den", true));
        assert_eq!(den.playback, Playback::Direct.as_str());
        assert_eq!(den.quality, Some(0));
        // a speaker that does not list its modes is offered every format
        assert_eq!(den.offered.len(), view.formats.len());
        assert_eq!(den.learned, None);
        assert!(!den.not_found);
    }

    #[test]
    fn every_reason_of_a_pause_has_its_line() {
        assert_eq!(
            paused_because(&PauseReason::SomethingElse).as_deref(),
            Some("The speaker plays something else")
        );
        assert_eq!(
            paused_because(&PauseReason::Refused("too much".to_string())).as_deref(),
            Some("The speaker refuses it: too much")
        );
        assert_eq!(
            paused_because(&PauseReason::SpeakerFailed("timeout".to_string())).as_deref(),
            Some("The speaker failed: timeout")
        );
    }

    fn playing(state: TransportState) -> Option<Playing> {
        Some(Playing {
            state,
            ..Playing::default()
        })
    }

    #[test]
    fn the_search_is_told_in_a_word_and_the_name_it_connects_to() {
        let mut player = Player::new(Vec::new(), None);
        for (search, word, to) in [
            (
                Search::Connecting("Kitchen".to_string()),
                "connecting",
                Some("Kitchen"),
            ),
            (Search::Scanning, "scanning", None),
            (Search::Merging, "merging", None),
            (Search::Idle, "idle", None),
        ] {
            *player.search_mut() = search;
            let view = View::of(&player, &Extras::default());
            assert_eq!(view.search, word);
            assert_eq!(view.connecting_to.as_deref(), to);
        }
    }

    #[test]
    fn a_transport_state_has_the_word_the_page_styles() {
        for (state, word) in [
            (TransportState::Playing, "playing"),
            (TransportState::Paused, "paused"),
            (TransportState::PausedRecording, "paused"),
            (TransportState::Stopped, "stopped"),
            (TransportState::Transitioning, "loading"),
            (TransportState::NoMediaPresent, "idle"),
        ] {
            assert_eq!(state_word(&state), word);
        }
    }

    #[test]
    fn the_signal_path_is_told_with_what_was_converted() {
        let kinds = [
            (SignalPath::Direct, "direct", None),
            (SignalPath::BitPerfect, "bit-perfect", None),
            (
                SignalPath::Converted {
                    rate: true,
                    depth: true,
                },
                "converted",
                Some("rate and depth"),
            ),
            (
                SignalPath::Converted {
                    rate: true,
                    depth: false,
                },
                "converted",
                Some("rate"),
            ),
            (
                SignalPath::Converted {
                    rate: false,
                    depth: true,
                },
                "converted",
                Some("depth"),
            ),
        ];
        for (path, kind, detail) in kinds {
            let shown = path_of(path);
            assert_eq!((shown.kind, shown.detail), (kind, detail));
        }
    }

    #[test]
    fn a_station_that_resumes_or_a_speaker_that_loads_is_told_so() {
        let mut player = Player::new(vec![station("Jazz")], None);
        *player.playing_mut() = playing(TransportState::Paused);
        player.set_resuming();
        assert_eq!(View::of(&player, &Extras::default()).now.phase, "resuming");
        player.clear_playback();
        *player.playing_mut() = playing(TransportState::Transitioning);
        assert_eq!(View::of(&player, &Extras::default()).now.phase, "loading");
    }

    #[test]
    fn the_speaker_that_plays_something_else_is_named_with_what_it_plays() {
        let mut player = Player::new(vec![station("Jazz")], None);
        *player.playing_mut() = Some(Playing {
            state: TransportState::Playing,
            title: Some("A podcast".to_string()),
            uri: Some("http://elsewhere.example/p.mp3".to_string()),
            ..Playing::default()
        });
        let view = View::of(&player, &Extras::default());
        assert_eq!(
            view.now.paused_because.as_deref(),
            Some("The speaker plays something else: A podcast")
        );
    }

    #[test]
    fn a_pause_with_no_speaker_still_shows_the_station_that_is_kept() {
        let mut jazz = station("Jazz");
        jazz.container = Some("Ogg FLAC".to_string());
        let mut player = Player::new(vec![jazz.clone()], None);
        *player.last_started_mut() = Some(jazz.url.clone());
        *player.pause_reason_mut() = Some(PauseReason::Gone("Kitchen".to_string()));
        let view = View::of(&player, &Extras::default());
        assert_eq!(view.now.phase, "state");
        assert_eq!(view.now.state.as_deref(), Some("paused"));
        assert_eq!(view.now.pause_action, "resume");
        assert_eq!(view.now.title.as_deref(), Some("Jazz"));
        assert_eq!(view.now.container.as_deref(), Some("Ogg FLAC"));
        assert_eq!(view.now.paused_because.as_deref(), Some("Kitchen is gone"));
    }

    #[test]
    fn the_song_and_the_next_station_are_shown() {
        let mut player = Player::new(vec![station("Jazz"), station("Rock")], None);
        *player.playing_mut() = Some(Playing {
            state: TransportState::Playing,
            station_url: Some(station("Jazz").url),
            ..Playing::default()
        });
        *player.track_mut() = Some(streamer_core::stream::TrackInfo {
            artist: Some("Miles".to_string()),
            title: Some("So What".to_string()),
            ..Default::default()
        });
        player.set_incoming(streamer_core::player::Incoming {
            name: "Rock".to_string(),
            live: None,
            buffer: None,
        });
        player.set_handover_in(std::time::Duration::from_millis(1500));
        let view = View::of(&player, &Extras::default());
        assert_eq!(
            view.now.track.map(|t| t.headline),
            Some(Some("Miles – So What".to_string()))
        );
        let next = view.now.next.unwrap();
        assert_eq!(
            (next.name.as_str(), next.buffer, next.plays_in),
            ("Rock", 0, Some(2))
        );
    }

    #[test]
    fn a_station_that_the_playlist_gave_no_status_shows_its_container_or_nothing() {
        let mut jazz = station("Jazz");
        assert_eq!(StationRow::of(0, &jazz).container, "");
        jazz.container = Some("MP3".to_string());
        assert_eq!(StationRow::of(0, &jazz).container, "MP3");
        jazz.status = Some("dead (404)".to_string());
        assert_eq!(StationRow::of(0, &jazz).container, "dead");
    }
}
