//! The actions of a renderer, answered for a card of this computer.
//!
//! The player talks to every device with the same calls (`SetAVTransportURI`, `Play`, ...). For a
//! card they end here, and are answered in the process: playing is a task that reads the pipe and
//! writes to the card (see `sink`), and the answers are the small XML strings that a speaker
//! would send.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::task::JoinHandle;

use super::output::{Card, SinkError};
use super::sink::{Played, run};
use super::volume::{level_of, set_level};
use crate::stream::pcm::OutputFormat;
use crate::stream::wavrelay::PipeHub;
use crate::upnp::{ControlError, LocalAnswer, LocalControl};

/// What the transport is doing, as `GetTransportInfo` says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Transport {
    Stopped,
    Playing,
    Paused,
}

#[derive(Debug)]
struct State {
    /// The address of the stream that was loaded.
    uri: String,
    transport: Transport,
    task: Option<JoinHandle<Result<(), SinkError>>>,
    played: Arc<Played>,
    /// The step that the volume was at before it was muted.
    unmuted: Option<u32>,
}

/// A card of this computer, answering as a renderer.
#[derive(Debug)]
pub struct LocalHandler {
    card: Card,
    modes: Arc<[OutputFormat]>,
    pipes: PipeHub,
    /// Held by the stream that has the card open.
    gate: Arc<tokio::sync::Mutex<()>>,
    state: Mutex<State>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn reply(inner: &str) -> Result<Vec<u8>, ControlError> {
    Ok(format!(
        "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><u:R xmlns:u=\"x\">{inner}</u:R></s:Body></s:Envelope>"
    )
    .into_bytes())
}

fn fault(code: u32, description: &str) -> ControlError {
    ControlError::Fault {
        code,
        description: description.to_string(),
    }
}

fn card_error(error: &SinkError) -> ControlError {
    fault(501, &error.0)
}

/// The text inside `<name>...</name>`, with the escapes of XML undone.
fn argument(arguments: &str, name: &str) -> Option<String> {
    let start = arguments.find(&format!("<{name}>"))? + name.len() + 2;
    let end = arguments[start..].find(&format!("</{name}>"))? + start;
    Some(
        arguments[start..end]
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&"),
    )
}

/// The path and query of an address: what a pipe is asked for.
fn target_of(uri: &str) -> String {
    match url::Url::parse(uri) {
        Ok(url) => match url.query() {
            Some(query) => format!("{}?{query}", url.path()),
            None => url.path().to_string(),
        },
        Err(_) => uri.to_string(),
    }
}

fn clock(seconds: u64) -> String {
    format!(
        "{}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

impl LocalHandler {
    /// A handler for `card`, which opens in these exact `modes`, reached through `pipes`.
    pub fn new(card: Card, modes: Arc<[OutputFormat]>, pipes: PipeHub) -> Arc<LocalHandler> {
        Arc::new(LocalHandler {
            card,
            modes,
            pipes,
            gate: Arc::new(tokio::sync::Mutex::new(())),
            state: Mutex::new(State {
                uri: String::new(),
                transport: Transport::Stopped,
                task: None,
                played: Arc::new(Played::default()),
                unmuted: None,
            }),
        })
    }

    /// Ends what plays: nothing more is written, and what the card holds is thrown away.
    fn halt(state: &mut State) {
        if let Some(task) = state.task.take() {
            task.abort();
        }
    }

    fn play(&self) -> Result<(), ControlError> {
        let mut state = lock(&self.state);
        if state.uri.is_empty() {
            return Err(fault(701, "nothing is loaded"));
        }
        // a resume after a pause is a new start of the stream: the player loads it again
        Self::halt(&mut state);
        let pipe = self
            .pipes
            .connect(&target_of(&state.uri))
            .map_err(|e| fault(501, &e.to_string()))?;
        state.played = Arc::new(Played::default());
        let (output, modes, played, gate) = (
            Arc::clone(&self.card.output),
            Arc::clone(&self.modes),
            Arc::clone(&state.played),
            Arc::clone(&self.gate),
        );
        state.task = Some(tokio::spawn(async move {
            let result = run(pipe, output, modes, played, gate).await;
            if let Err(error) = &result {
                tracing::warn!(%error, "local: the card stopped");
            }
            result
        }));
        state.transport = Transport::Playing;
        Ok(())
    }

    /// The transport as it is now: a task that has ended (the stream ended, or the card failed)
    /// is a stopped transport.
    fn transport(state: &mut State) -> Transport {
        if state.transport == Transport::Playing
            && state.task.as_ref().is_none_or(JoinHandle::is_finished)
        {
            state.transport = Transport::Stopped;
        }
        state.transport
    }

    fn volume(&self, action: &str, arguments: &str) -> Result<Vec<u8>, ControlError> {
        let mixer = &*self.card.mixer;
        let steps = mixer.steps();
        match action {
            "GetVolume" => {
                let step = mixer.get().map_err(|e| card_error(&e))?;
                reply(&format!(
                    "<CurrentVolume>{}</CurrentVolume>",
                    level_of(step, steps)
                ))
            }
            "SetVolume" => {
                let level = argument(arguments, "DesiredVolume")
                    .and_then(|v| v.trim().parse::<u32>().ok())
                    .ok_or_else(|| fault(402, "invalid arguments"))?;
                lock(&self.state).unmuted = None;
                set_level(mixer, u8::try_from(level.min(100)).unwrap_or(100))
                    .map_err(|e| card_error(&e))?;
                reply("")
            }
            "GetMute" => {
                let muted = lock(&self.state).unmuted.is_some();
                reply(&format!("<CurrentMute>{}</CurrentMute>", u8::from(muted)))
            }
            "SetMute" => {
                let mute = argument(arguments, "DesiredMute").is_some_and(|v| v.trim() == "1");
                let mut state = lock(&self.state);
                if mute && state.unmuted.is_none() {
                    // the card has no mute switch: the level is kept and the volume goes to 0
                    state.unmuted = Some(mixer.get().map_err(|e| card_error(&e))?);
                    mixer.set(0).map_err(|e| card_error(&e))?;
                } else if !mute && let Some(step) = state.unmuted.take() {
                    mixer.set(step).map_err(|e| card_error(&e))?;
                }
                reply("")
            }
            _ => Err(fault(401, "Invalid Action")),
        }
    }
}

impl LocalControl for LocalHandler {
    fn action<'a>(&'a self, name: &'a str, arguments: &'a str) -> LocalAnswer<'a> {
        Box::pin(async move {
            match name {
                // WAV and nothing else: so the player sends it, and never the station itself
                "GetProtocolInfo" => reply("<Source></Source><Sink>http-get:*:audio/wav:*</Sink>"),
                "SetAVTransportURI" => {
                    let uri = argument(arguments, "CurrentURI")
                        .ok_or_else(|| fault(402, "invalid arguments"))?;
                    let mut state = lock(&self.state);
                    Self::halt(&mut state);
                    state.uri = uri;
                    state.transport = Transport::Stopped;
                    reply("")
                }
                "Play" => self.play().and_then(|()| reply("")),
                "Pause" | "Stop" => {
                    let mut state = lock(&self.state);
                    Self::halt(&mut state);
                    state.transport = if name == "Stop" {
                        Transport::Stopped
                    } else {
                        Transport::Paused
                    };
                    reply("")
                }
                "GetTransportInfo" => {
                    let mut state = lock(&self.state);
                    let text = match Self::transport(&mut state) {
                        Transport::Stopped => "STOPPED",
                        Transport::Playing => "PLAYING",
                        Transport::Paused => "PAUSED_PLAYBACK",
                    };
                    reply(&format!(
                        "<CurrentTransportState>{text}</CurrentTransportState><CurrentTransportStatus>OK</CurrentTransportStatus><CurrentSpeed>1</CurrentSpeed>"
                    ))
                }
                "GetPositionInfo" => {
                    let state = lock(&self.state);
                    reply(&format!(
                        "<TrackURI>{}</TrackURI><RelTime>{}</RelTime><TrackDuration>NOT_IMPLEMENTED</TrackDuration>",
                        crate::upnp::control::escape(&state.uri),
                        clock(state.played.seconds())
                    ))
                }
                "GetVolume" | "SetVolume" | "GetMute" | "SetMute" => self.volume(name, arguments),
                // the rest is not what a card does; nothing waits for `SetNextAVTransportURI`
                _ => Err(fault(401, "Invalid Action")),
            }
        })
    }
}

impl Drop for LocalHandler {
    fn drop(&mut self) {
        Self::halt(&mut lock(&self.state));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::Mixer;
    use crate::local::output::{Output, PcmOut};

    /// A card that cannot be opened, with a volume that is at step 4 of 10, or that is broken.
    struct Nothing;

    impl Output for Nothing {
        fn open(&self, _mode: OutputFormat) -> Result<Box<dyn PcmOut>, SinkError> {
            Err(SinkError("no card".into()))
        }
    }

    struct Knob {
        step: Mutex<u32>,
        broken: bool,
    }

    impl Mixer for Knob {
        fn steps(&self) -> u32 {
            10
        }
        fn get(&self) -> Result<u32, SinkError> {
            if self.broken {
                return Err(SinkError("the knob is broken".into()));
            }
            Ok(*lock(&self.step))
        }
        fn set(&self, step: u32) -> Result<(), SinkError> {
            if self.broken {
                return Err(SinkError("the knob is broken".into()));
            }
            *lock(&self.step) = step;
            Ok(())
        }
    }

    fn handler(broken: bool) -> Arc<LocalHandler> {
        LocalHandler::new(
            Card {
                output: Arc::new(Nothing),
                mixer: Arc::new(Knob {
                    step: Mutex::new(4),
                    broken,
                }),
            },
            Arc::from(vec![OutputFormat {
                rate: 44_100,
                bits: 16,
            }]),
            PipeHub::new(),
        )
    }

    async fn ask(
        handler: &LocalHandler,
        action: &str,
        arguments: &str,
    ) -> Result<String, ControlError> {
        handler
            .action(action, arguments)
            .await
            .map(|bytes| String::from_utf8(bytes).unwrap())
    }

    fn fault_code(result: Result<String, ControlError>) -> u32 {
        match result {
            Err(ControlError::Fault { code, .. }) => code,
            other => panic!("a fault was expected, not {other:?}"),
        }
    }

    #[test]
    fn the_target_of_an_address_is_its_path_and_its_query() {
        assert_eq!(
            target_of("http://127.0.0.1:1/stream.wav?x=1"),
            "/stream.wav?x=1"
        );
        assert_eq!(target_of("http://127.0.0.1:1/stream.wav"), "/stream.wav");
        assert_eq!(target_of("not an address"), "not an address");
    }

    #[tokio::test]
    async fn nothing_plays_before_something_is_loaded_and_what_is_loaded_needs_a_stream() {
        let card = handler(false);
        assert_eq!(fault_code(ask(&card, "Play", "").await), 701);
        assert_eq!(fault_code(ask(&card, "SetAVTransportURI", "").await), 402);
        ask(
            &card,
            "SetAVTransportURI",
            "<CurrentURI>http://127.0.0.1:1/live.wav?a=1&amp;b=2</CurrentURI>",
        )
        .await
        .unwrap();
        // nothing serves the stream: the card cannot be given one
        assert_eq!(fault_code(ask(&card, "Play", "").await), 501);
        let position = ask(&card, "GetPositionInfo", "").await.unwrap();
        assert!(position.contains("live.wav?a=1&amp;b=2"), "{position}");
        assert!(position.contains("0:00:00"), "{position}");
    }

    #[tokio::test]
    async fn pause_and_stop_are_told_by_the_state_and_other_actions_are_invalid() {
        let card = handler(false);
        ask(&card, "Pause", "").await.unwrap();
        assert!(
            ask(&card, "GetTransportInfo", "")
                .await
                .unwrap()
                .contains("PAUSED_PLAYBACK")
        );
        ask(&card, "Stop", "").await.unwrap();
        assert!(
            ask(&card, "GetTransportInfo", "")
                .await
                .unwrap()
                .contains("STOPPED")
        );
        assert_eq!(fault_code(ask(&card, "Seek", "").await), 401);
        assert_eq!(fault_code(ask(&card, "Nope", "").await), 401);
    }

    #[tokio::test]
    async fn the_volume_is_read_set_and_muted_and_a_broken_knob_is_a_fault() {
        let card = handler(false);
        assert!(
            ask(&card, "GetVolume", "")
                .await
                .unwrap()
                .contains("<CurrentVolume>44</CurrentVolume>")
        );
        assert_eq!(
            fault_code(ask(&card, "SetVolume", "<DesiredVolume>x</DesiredVolume>").await),
            402
        );
        ask(&card, "SetVolume", "<DesiredVolume>100</DesiredVolume>")
            .await
            .unwrap();
        ask(&card, "SetMute", "<DesiredMute>1</DesiredMute>")
            .await
            .unwrap();
        assert!(
            ask(&card, "GetMute", "")
                .await
                .unwrap()
                .contains("<CurrentMute>1</CurrentMute>")
        );
        ask(&card, "SetMute", "<DesiredMute>0</DesiredMute>")
            .await
            .unwrap();
        assert!(
            ask(&card, "GetMute", "")
                .await
                .unwrap()
                .contains("<CurrentMute>0</CurrentMute>")
        );
        let broken = handler(true);
        assert_eq!(fault_code(ask(&broken, "GetVolume", "").await), 501);
        assert_eq!(
            fault_code(ask(&broken, "SetVolume", "<DesiredVolume>5</DesiredVolume>").await),
            501
        );
        assert_eq!(
            fault_code(ask(&broken, "SetMute", "<DesiredMute>1</DesiredMute>").await),
            501
        );
    }
}
