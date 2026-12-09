//! `play_stream` against a fake renderer that behaves like the real ones do right after a new
//! stream is loaded: it is `TRANSITIONING` for a while, refuses `Play` then, or ignores it.
#![allow(clippy::unwrap_used)] // an integration test fails by panicking

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use streamer_core::upnp::{AvTransport, ControlError, PlayTiming, Service, ServiceKind};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Quirk {
    /// A well-behaved renderer.
    None,
    /// `Play` while loading is refused with UPnP error 701.
    RefusesPlayWhileLoading,
    /// The first `Play` is accepted but ignored, and the renderer stays stopped.
    IgnoresFirstPlay,
    /// `Play` is always accepted and ignored.
    NeverPlays,
}

#[derive(Debug)]
struct Sim {
    quirk: Quirk,
    state: String,
    loading_polls: u32,
    plays: u32,
    set_uris: u32,
    next_uris: u32,
}

async fn renderer(quirk: Quirk, loading_polls: u32) -> (AvTransport, Arc<Mutex<Sim>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    let sim = Arc::new(Mutex::new(Sim {
        quirk,
        state: "STOPPED".to_string(),
        loading_polls,
        plays: 0,
        set_uris: 0,
        next_uris: 0,
    }));
    let shared = Arc::clone(&sim);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let sim = Arc::clone(&shared);
            tokio::spawn(async move {
                let mut data = Vec::new();
                let mut buffer = [0u8; 4096];
                // read the headers and then as much body as Content-Length says
                loop {
                    let n = socket.read(&mut buffer).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    data.extend_from_slice(&buffer[..n]);
                    let text = String::from_utf8_lossy(&data).to_string();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let length = text[..end]
                            .lines()
                            .find_map(|l| {
                                l.to_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(str::to_string)
                            })
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        if data.len() >= end + 4 + length {
                            break;
                        }
                    }
                }
                let request = String::from_utf8_lossy(&data).to_string();
                let action = request
                    .lines()
                    .find_map(|l| {
                        l.to_lowercase()
                            .starts_with("soapaction:")
                            .then(|| l.to_string())
                    })
                    .unwrap_or_default();
                let reply = answer(&sim, &action);
                let _ = socket.write_all(reply.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });

    let service = Service {
        service_type: "urn:schemas-upnp-org:service:AVTransport:1".to_string(),
        kind: ServiceKind::AVTransport,
        version: 1,
        service_id: String::new(),
        scpd_url: format!("http://{addr}/scpd"),
        control_url: format!("http://{addr}/ctl"),
        event_sub_url: None,
    };
    (AvTransport::new(&service, "127.0.0.1").unwrap(), sim)
}

fn http(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\ncontent-type: text/xml\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn answer(sim: &Mutex<Sim>, action: &str) -> String {
    let mut sim = sim.lock().unwrap();
    let envelope = |inner: &str| {
        format!(
            "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body>{inner}</s:Body></s:Envelope>"
        )
    };
    if action.contains("SetNextAVTransportURI") {
        // what plays goes on: only what comes after it is set
        sim.next_uris += 1;
        return http(
            "200 OK",
            &envelope("<u:SetNextAVTransportURIResponse xmlns:u=\"x\"/>"),
        );
    }
    if action.contains("SetAVTransportURI") {
        sim.set_uris += 1;
        sim.state = "TRANSITIONING".to_string();
        return http(
            "200 OK",
            &envelope("<u:SetAVTransportURIResponse xmlns:u=\"x\"/>"),
        );
    }
    if action.contains("GetTransportInfo") {
        if sim.state == "TRANSITIONING" {
            if sim.loading_polls > 0 {
                sim.loading_polls -= 1;
            } else {
                sim.state = "STOPPED".to_string();
            }
        }
        let body = format!(
            "<u:GetTransportInfoResponse xmlns:u=\"x\"><CurrentTransportState>{}</CurrentTransportState></u:GetTransportInfoResponse>",
            sim.state
        );
        return http("200 OK", &envelope(&body));
    }
    if action.contains("#Play") {
        sim.plays += 1;
        if sim.state == "TRANSITIONING" && sim.quirk == Quirk::RefusesPlayWhileLoading {
            // loading goes on while Play is being refused, as it does on a real renderer
            if sim.loading_polls > 0 {
                sim.loading_polls -= 1;
            } else {
                sim.state = "STOPPED".to_string();
            }
            let fault = "<s:Fault><detail><UPnPError xmlns=\"urn:schemas-upnp-org:control-1-0\"><errorCode>701</errorCode><errorDescription>Transition not available</errorDescription></UPnPError></detail></s:Fault>";
            return http("500 Internal Server Error", &envelope(fault));
        }
        let ignored = match sim.quirk {
            Quirk::IgnoresFirstPlay => sim.plays == 1,
            Quirk::NeverPlays => true,
            _ => false,
        };
        if !ignored {
            sim.state = "PLAYING".to_string();
        }
        return http("200 OK", &envelope("<u:PlayResponse xmlns:u=\"x\"/>"));
    }
    http("200 OK", &envelope("<u:Response xmlns:u=\"x\"/>"))
}

fn quick() -> PlayTiming {
    PlayTiming {
        poll: Duration::from_millis(10),
        load_timeout: Duration::from_millis(500),
        start_timeout: Duration::from_millis(400),
        stalled_after: Duration::from_millis(50),
        attempts: 3,
    }
}

async fn play(transport: &AvTransport) -> Result<(), ControlError> {
    transport
        .play_stream_with("http://example.org/s", "Station", None, quick())
        .await
}

#[tokio::test]
async fn a_well_behaved_renderer_gets_one_play() {
    let (transport, sim) = renderer(Quirk::None, 2).await;
    play(&transport).await.unwrap();
    let sim = sim.lock().unwrap();
    assert_eq!(
        (sim.set_uris, sim.plays, sim.state.as_str()),
        (1, 1, "PLAYING")
    );
}

#[tokio::test]
async fn play_waits_until_the_stream_is_loaded() {
    // the renderer refuses Play while loading, so Play must not be sent before it is loaded
    let (transport, sim) = renderer(Quirk::RefusesPlayWhileLoading, 3).await;
    play(&transport).await.unwrap();
    let sim = sim.lock().unwrap();
    assert_eq!(sim.plays, 1, "Play was sent once, after loading");
    assert_eq!(sim.state, "PLAYING");
}

#[tokio::test]
async fn a_busy_renderer_is_asked_again() {
    // loading takes longer than the wait for it, so the first Play is refused with 701
    let (transport, sim) = renderer(Quirk::RefusesPlayWhileLoading, 40).await;
    let timing = PlayTiming {
        load_timeout: Duration::from_millis(30),
        attempts: 50,
        ..quick()
    };
    transport
        .play_stream_with("http://example.org/s", "S", None, timing)
        .await
        .unwrap();
    assert!(sim.lock().unwrap().plays > 1);
}

#[tokio::test]
async fn an_ignored_play_is_sent_again() {
    let (transport, sim) = renderer(Quirk::IgnoresFirstPlay, 1).await;
    play(&transport).await.unwrap();
    let sim = sim.lock().unwrap();
    assert_eq!(sim.plays, 2);
    assert_eq!(sim.state, "PLAYING");
}

#[tokio::test]
async fn a_renderer_that_never_plays_is_an_error() {
    let (transport, sim) = renderer(Quirk::NeverPlays, 1).await;
    assert_eq!(play(&transport).await, Err(ControlError::DidNotStart));
    assert_eq!(sim.lock().unwrap().plays, 3, "Play was sent three times");
}

#[tokio::test]
async fn the_next_track_is_set_without_touching_the_one_that_plays() {
    use streamer_core::stream::TrackInfo;
    use streamer_core::upnp::StreamMeta;
    let (transport, sim) = renderer(Quirk::None, 0).await;
    play(&transport).await.unwrap();
    assert_eq!(sim.lock().unwrap().state, "PLAYING");
    let track = TrackInfo {
        artist: Some("Thompson Twins".to_string()),
        title: Some("Hold Me Now".to_string()),
        ..TrackInfo::default()
    };
    let meta = StreamMeta {
        station: "Rock FM",
        logo: None,
        mime: Some("audio/flac"),
        track: Some(&track),
        audio: None,
    };
    transport
        .set_next_stream_meta("http://192.168.0.2:1/a.flac?next=1", &meta)
        .await
        .unwrap();
    let sim = sim.lock().unwrap();
    assert_eq!(sim.next_uris, 1);
    assert_eq!(sim.set_uris, 1, "the current track was not set again");
    assert_eq!(sim.state, "PLAYING", "and it goes on playing");
}
