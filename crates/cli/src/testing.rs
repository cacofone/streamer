//! A speaker in this process, for the tests of the commands: it keeps a state, an address, a
//! volume and a mute, and answers a fault to everything when it is told to refuse.

use std::sync::{Arc, Mutex};

use streamer_core::renderer::Renderer;
use streamer_core::upnp::{AvTransport, ControlError, LocalAnswer, LocalControl, RenderingControl};

#[derive(Debug)]
pub(crate) struct Speaker {
    pub volume: Mutex<u8>,
    pub muted: Mutex<bool>,
    pub state: Mutex<&'static str>,
    pub uri: Mutex<String>,
    /// The length the speaker says the track has; none for a live stream.
    pub duration: Mutex<Option<&'static str>>,
    pub refuses: bool,
}

fn reply(inner: &str) -> Result<Vec<u8>, ControlError> {
    Ok(format!(
        "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><u:R xmlns:u=\"x\">{inner}</u:R></s:Body></s:Envelope>"
    )
    .into_bytes())
}

fn between<'a>(text: &'a str, open: &str, close: &str) -> &'a str {
    let start = text.find(open).unwrap() + open.len();
    let end = text.find(close).unwrap();
    &text[start..end]
}

impl LocalControl for Speaker {
    fn action<'a>(&'a self, name: &'a str, arguments: &'a str) -> LocalAnswer<'a> {
        Box::pin(async move {
            if self.refuses {
                return Err(ControlError::Fault {
                    code: 501,
                    description: "Action Failed".into(),
                });
            }
            match name {
                "GetVolume" => reply(&format!(
                    "<CurrentVolume>{}</CurrentVolume>",
                    self.volume.lock().unwrap()
                )),
                "SetVolume" => {
                    *self.volume.lock().unwrap() =
                        between(arguments, "<DesiredVolume>", "</DesiredVolume>")
                            .parse()
                            .unwrap();
                    reply("")
                }
                "GetMute" => reply(&format!(
                    "<CurrentMute>{}</CurrentMute>",
                    u8::from(*self.muted.lock().unwrap())
                )),
                "SetMute" => {
                    *self.muted.lock().unwrap() =
                        between(arguments, "<DesiredMute>", "</DesiredMute>") == "1";
                    reply("")
                }
                "SetAVTransportURI" => {
                    *self.uri.lock().unwrap() =
                        between(arguments, "<CurrentURI>", "</CurrentURI>").to_string();
                    reply("")
                }
                "Play" => {
                    *self.state.lock().unwrap() = "PLAYING";
                    reply("")
                }
                "Stop" => {
                    *self.state.lock().unwrap() = "STOPPED";
                    reply("")
                }
                "GetTransportInfo" => reply(&format!(
                    "<CurrentTransportState>{}</CurrentTransportState>",
                    self.state.lock().unwrap()
                )),
                "GetPositionInfo" => reply(&format!(
                    "<TrackURI>{}</TrackURI><RelTime>0:01:00</RelTime><TrackDuration>{}</TrackDuration>",
                    self.uri.lock().unwrap(),
                    self.duration.lock().unwrap().unwrap_or("NOT_IMPLEMENTED")
                )),
                _ => reply(""),
            }
        })
    }
}

/// A speaker named Kitchen at this volume, and the way to look at what became of it.
pub(crate) fn speaker(refuses: bool, volume: u8) -> (Renderer, Arc<Speaker>) {
    let speaker = Arc::new(Speaker {
        volume: Mutex::new(volume),
        muted: Mutex::new(false),
        state: Mutex::new("STOPPED"),
        uri: Mutex::new(String::new()),
        duration: Mutex::new(None),
        refuses,
    });
    let handler: Arc<dyn LocalControl> = speaker.clone();
    let renderer = Renderer {
        name: "Kitchen".to_string(),
        model: None,
        uuid: "u1".to_string(),
        address: "127.0.0.1".to_string(),
        location: String::new(),
        transport: AvTransport::local(Arc::clone(&handler)),
        volume: Some(RenderingControl::local(handler)),
        connection: None,
        local: None,
    };
    (renderer, speaker)
}
