use super::*;
use crate::session::HandoffMode;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

mod commands;
mod fifo_pause;
mod local;

const OGG_FLAC: &[u8] = include_bytes!("../../../tests/fixtures/flac/tone440.oga");

/// [`super::execute`] for the tests that do not look at the messages sent meanwhile.
async fn execute(
    command: Command,
    renderer: Renderer,
    stations: &[Station],
    control: Control<'_>,
    options: PcmOptions,
) -> Msg {
    let (events, _unused) = tokio::sync::mpsc::unbounded_channel();
    super::execute(
        command,
        renderer,
        stations,
        control,
        options,
        &FormatCaps::new(),
        &events,
    )
    .await
}

/// A station that answers every request with an Ogg FLAC stream (16-bit/44.1 kHz).
async fn station() -> String {
    station_serving(OGG_FLAC).await
}

/// A station that answers every request with this body.
async fn station_serving(body: &'static [u8]) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buffer = [0u8; 2048];
                let _ = socket.read(&mut buffer).await;
                let _ = socket
                    .write_all(b"HTTP/1.0 200 OK\r\nContent-Type: audio/flac\r\n\r\n")
                    .await;
                let _ = socket.write_all(body).await;
            });
        }
    });
    format!("http://127.0.0.1:{port}/live")
}

/// A renderer whose transport answers like a renderer that plays a relayed stream: the address
/// it reports as playing is the relay's, not the station's.
async fn renderer_playing(reported: &'static str) -> Renderer {
    fake_renderer(reported).await.0
}

/// Like [`renderer_playing`], and also the names of the actions it was asked to do.
async fn fake_renderer(reported: &'static str) -> (Renderer, Arc<std::sync::Mutex<Vec<String>>>) {
    fake_renderer_saying(reported, "").await
}

/// A fake renderer that reports this metadata (DIDL-Lite) as what it plays.
async fn fake_renderer_saying(
    reported: &'static str,
    playing_metadata: &'static str,
) -> (Renderer, Arc<std::sync::Mutex<Vec<String>>>) {
    let actions = Arc::new(std::sync::Mutex::new(Vec::new()));
    let recorded = Arc::clone(&actions);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let recorded = Arc::clone(&recorded);
            tokio::spawn(async move {
                let mut data = Vec::new();
                let mut buffer = [0u8; 4096];
                // read the request: headers, then the body they announce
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
                                    .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if data.len() >= end + 4 + length {
                            break;
                        }
                    }
                }
                let request = String::from_utf8_lossy(&data).to_string();
                let action = request
                    .lines()
                    .find(|l| l.to_lowercase().starts_with("soapaction:"))
                    .and_then(|l| l.split('#').nth(1))
                    .map(|a| a.trim().trim_end_matches('"').to_string())
                    .unwrap_or_default();
                recorded.lock().unwrap().push(action);
                // the metadata that it was given with the address, as text
                if let (Some(a), Some(b)) = (
                    request.find("<CurrentURIMetaData>"),
                    request.find("</CurrentURIMetaData>"),
                ) {
                    let text = &request[a + "<CurrentURIMetaData>".len()..b];
                    let text = text
                        .replace("&lt;", "<")
                        .replace("&gt;", ">")
                        .replace("&quot;", "\"")
                        .replace("&apos;", "'")
                        .replace("&amp;", "&");
                    recorded.lock().unwrap().push(format!("meta={text}"));
                }
                if let Some(start) = request.find("<CurrentURI>") {
                    let rest = &request[start + "<CurrentURI>".len()..];
                    if let Some(end) = rest.find("</CurrentURI>") {
                        recorded
                            .lock()
                            .unwrap()
                            .push(format!("uri={}", &rest[..end]));
                    }
                }
                let inner = if request.contains("GetProtocolInfo") {
                    // like a hi-res renderer: plain FLAC and WAV, no Ogg
                    "<Source></Source><Sink>http-get:*:audio/flac:*,http-get:*:audio/mpeg:*,http-get:*:audio/wav:*</Sink>".to_string()
                } else if request.contains("GetTransportInfo") {
                    "<CurrentTransportState>PLAYING</CurrentTransportState>".to_string()
                } else {
                    format!(
                        "<TrackURI>{reported}</TrackURI><TrackMetaData>{playing_metadata}</TrackMetaData><RelTime>0:00:10</RelTime><TrackDuration>NOT_IMPLEMENTED</TrackDuration>"
                    )
                };
                let body = format!(
                    "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><u:R xmlns:u=\"x\">{inner}</u:R></s:Body></s:Envelope>"
                );
                let reply = format!(
                    "HTTP/1.0 200 OK\r\ncontent-type: text/xml\r\ncontent-length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            });
        }
    });
    let service = crate::upnp::Service {
        service_type: "urn:schemas-upnp-org:service:AVTransport:1".to_string(),
        kind: crate::upnp::ServiceKind::AVTransport,
        version: 1,
        service_id: String::new(),
        scpd_url: format!("http://127.0.0.1:{port}/scpd"),
        control_url: format!("http://127.0.0.1:{port}/ctl"),
        event_sub_url: None,
    };
    let connection_service = crate::upnp::Service {
        service_type: "urn:schemas-upnp-org:service:ConnectionManager:1".to_string(),
        kind: crate::upnp::ServiceKind::ConnectionManager,
        ..service.clone()
    };
    let renderer = Renderer {
        name: "Fake".to_string(),
        model: None,
        uuid: "fake".to_string(),
        address: "127.0.0.1".to_string(),
        location: "http://127.0.0.1/desc.xml".to_string(),
        transport: crate::upnp::AvTransport::new(&service, "127.0.0.1").unwrap(),
        volume: None,
        connection: crate::upnp::ConnectionManager::new(&connection_service, "127.0.0.1").ok(),
        local: None,
    };
    (renderer, actions)
}

/// Options for tests: a short buffer, and any free port.
fn quick() -> PcmOptions {
    PcmOptions {
        prefill: Duration::from_millis(100),
        load_limit: Duration::from_secs(3),
        relay: crate::stream::wavrelay::RelayOptions {
            port: 0,
            ..Default::default()
        },
        handoff: HandoffMode::Gapless,
    }
}

#[tokio::test]
async fn a_stream_that_is_not_in_the_playlist_is_reloaded_from_what_the_renderer_has() {
    let (renderer, actions) = fake_renderer("http://192.168.0.121:44575/token.wav").await;
    let msg = execute(
        Command::Resume,
        renderer,
        &playlist_stations(),
        Control { session: None },
        PcmOptions::default(),
    )
    .await;
    assert!(matches!(msg, Msg::Done(_)));
    assert!(
        actions
            .lock()
            .unwrap()
            .contains(&"SetAVTransportURI".to_string())
    );
}

#[tokio::test]
async fn an_automatic_start_plays_like_a_manual_one() {
    let (renderer, actions) = fake_renderer("http://127.0.0.1:1/x.flac").await;
    let (events, _received) = tokio::sync::mpsc::unbounded_channel();
    let msg = super::execute(
        Command::AutoPlay(served_station().await),
        renderer,
        &[],
        Control { session: None },
        quick(),
        &FormatCaps::new(),
        &events,
    )
    .await;
    assert!(matches!(msg, Msg::Playing { .. }), "{msg:?}");
    let actions = actions.lock().unwrap();
    assert_eq!(
        actions
            .iter()
            .filter(|a| a.as_str() == "SetAVTransportURI")
            .count(),
        1,
        "loaded once: a start that works is not repeated"
    );
}

/// A station for the Play tests that really plays: it is served by this test.
async fn served_station() -> Station {
    Station {
        name: "Jazz FM".to_string(),
        url: station().await,
        container: Some("Ogg FLAC".to_string()),
        ..Station::default()
    }
}

/// A station nothing listens at.
fn unreachable_station() -> Station {
    Station {
        name: "Jazz FM".to_string(),
        url: "http://127.0.0.1:1/live".to_string(),
        container: Some("Ogg FLAC".to_string()),
        ..Station::default()
    }
}

#[tokio::test]
async fn a_station_tells_about_its_buffer_the_moment_it_starts_loading() {
    let (renderer, _) = fake_renderer("http://127.0.0.1:1/x.wav").await;
    let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
    let msg = super::execute(
        Command::Play(served_station().await),
        renderer,
        &[],
        Control { session: None },
        quick(),
        &FormatCaps::new(),
        &events,
    )
    .await;
    let Msg::Playing { session, .. } = &msg else {
        panic!("{msg:?}");
    };
    // the buffer was announced while the station was loading, before the result
    let Ok(Msg::Loading(live)) = received.try_recv() else {
        panic!("the buffer was not announced");
    };
    assert_eq!(live.status().prefill, Duration::from_millis(100));
    assert!(received.try_recv().is_err(), "once");
    // the renderer is given one address, and it is the one of the stream
    assert!(session.url().ends_with("/stream.wav"), "{}", session.url());
}

#[tokio::test]
async fn a_station_that_is_down_is_given_to_the_renderer_with_silence_and_the_renderer_is_stopped()
{
    let (renderer, actions) = fake_renderer("http://127.0.0.1:1/x.flac").await;
    let (events, _received) = tokio::sync::mpsc::unbounded_channel();
    let msg = super::execute(
        Command::Switch(unreachable_station()),
        renderer,
        &[],
        Control { session: None },
        quick(),
        &FormatCaps::new(),
        &events,
    )
    .await;
    assert!(
        matches!(
            &msg,
            Msg::SwitchFailed {
                failure: SwitchFailure::Station(_),
                ..
            }
        ),
        "{msg:?}"
    );
    // the stream is served at once, so that the renderer starts while the station fills; a
    // station that does not fill ends the start, and the renderer is stopped
    let position = |name: &str| actions.lock().unwrap().iter().rposition(|a| a == name);
    assert!(position("SetAVTransportURI").is_some());
    for _ in 0..20 {
        if position("Stop") > position("SetAVTransportURI") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        position("Stop") > position("SetAVTransportURI"),
        "the renderer is stopped after the failed start: {:?}",
        actions.lock().unwrap()
    );
}

#[tokio::test]
async fn the_song_that_a_renderer_reports_for_a_direct_stream_is_picked_up() {
    // the renderer read the song from the stream itself and reports it
    let didl = "&lt;DIDL-Lite xmlns=&quot;urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/&quot; xmlns:dc=&quot;http://purl.org/dc/elements/1.1/&quot; xmlns:upnp=&quot;urn:schemas-upnp-org:metadata-1-0/upnp/&quot;&gt;&lt;item id=&quot;0&quot; parentID=&quot;-1&quot; restricted=&quot;1&quot;&gt;&lt;dc:title&gt;Hold Me Now&lt;/dc:title&gt;&lt;upnp:artist&gt;Thompson Twins&lt;/upnp:artist&gt;&lt;upnp:album&gt;Greatest Hits&lt;/upnp:album&gt;&lt;upnp:class&gt;object.item.audioItem&lt;/upnp:class&gt;&lt;/item&gt;&lt;/DIDL-Lite&gt;";
    let (renderer, _) = fake_renderer_saying("http://example.org/jazz", didl).await;
    let playing = read_state(&renderer, &playlist_stations()).await.unwrap();
    let track = playing.track.expect("the reported song");
    assert_eq!(
        track.headline().as_deref(),
        Some("Thompson Twins – Hold Me Now")
    );
    assert_eq!(track.album.as_deref(), Some("Greatest Hits"));
}

#[tokio::test]
async fn quotation_marks_that_a_renderer_reports_for_what_it_does_not_know_are_nothing() {
    // empty tags sent as "" by a station, and passed on by the renderer
    let didl = "&lt;DIDL-Lite xmlns=&quot;urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/&quot; xmlns:dc=&quot;http://purl.org/dc/elements/1.1/&quot; xmlns:upnp=&quot;urn:schemas-upnp-org:metadata-1-0/upnp/&quot;&gt;&lt;item id=&quot;0&quot; parentID=&quot;-1&quot; restricted=&quot;1&quot;&gt;&lt;dc:title&gt;&quot;&quot;&lt;/dc:title&gt;&lt;upnp:artist&gt;&quot;&quot;&lt;/upnp:artist&gt;&lt;upnp:album&gt;&quot;&quot;&lt;/upnp:album&gt;&lt;upnp:class&gt;object.item.audioItem&lt;/upnp:class&gt;&lt;/item&gt;&lt;/DIDL-Lite&gt;";
    // a station the playlist does not know, so that the title would be the renderer's
    let (renderer, _) = fake_renderer_saying("http://elsewhere.example/x", didl).await;
    let playing = read_state(&renderer, &playlist_stations()).await.unwrap();
    assert_eq!(
        playing.track, None,
        "no song, not a song of two quotation marks"
    );
    assert_eq!(playing.title, None, "and no title of two quotation marks");
}

/// DIDL-Lite, escaped for the answer of the fake renderer, with these fields.
fn didl_saying(fields: &str) -> &'static str {
    let didl = format!(
        "<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\"><item id=\"0\" parentID=\"-1\" restricted=\"1\">{fields}<upnp:class>object.item.audioItem</upnp:class></item></DIDL-Lite>"
    );
    let escaped = didl
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;");
    Box::leak(escaped.into_boxed_str())
}

#[tokio::test]
async fn the_station_name_echoed_by_the_renderer_is_no_song_even_before_the_station_is_known() {
    // the moment after a start: the renderer says the name of the station it was told, and
    // the address it plays is not matched to a station yet, so nothing says which one it is
    let didl = didl_saying("<dc:title>Rock FM</dc:title>");
    let (renderer, _) =
        fake_renderer_saying("http://192.168.0.121:1/not-matched-yet.flac", didl).await;
    let playing = read_state(&renderer, &playlist_stations()).await.unwrap();
    assert_eq!(playing.station_url, None, "not matched");
    assert_eq!(playing.track, None, "and still not shown as a song");
}

#[tokio::test]
async fn the_name_of_any_station_is_left_out_whatever_its_case_and_spaces() {
    for echoed in ["Rock FM", "rock fm", "  ROCK FM ", "Jazz FM"] {
        let didl = didl_saying(&format!(
            "<dc:title>{echoed}</dc:title><upnp:album>{echoed}</upnp:album>"
        ));
        let (renderer, _) = fake_renderer_saying("http://elsewhere.example/x", didl).await;
        let playing = read_state(&renderer, &playlist_stations()).await.unwrap();
        assert_eq!(playing.track, None, "{echoed:?}");
    }
}

#[tokio::test]
async fn a_real_song_keeps_its_title_and_artist_and_loses_the_station_name_as_album() {
    // we told the renderer the station as the album, because the station gave no album
    let didl = didl_saying(
        "<dc:title>Hold Me Now</dc:title><upnp:artist>Thompson Twins</upnp:artist><upnp:album>Rock FM</upnp:album>",
    );
    let (renderer, _) = fake_renderer_saying("http://elsewhere.example/x", didl).await;
    let playing = read_state(&renderer, &playlist_stations()).await.unwrap();
    let track = playing.track.expect("the song");
    assert_eq!(
        track.headline().as_deref(),
        Some("Thompson Twins – Hold Me Now")
    );
    assert_eq!(track.album, None, "the station's name is not an album");
    assert_eq!(track.details(), None);
}

#[tokio::test]
async fn the_name_of_the_station_that_a_renderer_reports_is_not_taken_for_a_song() {
    // we told the renderer the station's name as the title: that is no song
    let didl = "&lt;DIDL-Lite xmlns=&quot;urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/&quot; xmlns:dc=&quot;http://purl.org/dc/elements/1.1/&quot; xmlns:upnp=&quot;urn:schemas-upnp-org:metadata-1-0/upnp/&quot;&gt;&lt;item id=&quot;0&quot; parentID=&quot;-1&quot; restricted=&quot;1&quot;&gt;&lt;dc:title&gt;Jazz FM&lt;/dc:title&gt;&lt;upnp:class&gt;object.item.audioItem&lt;/upnp:class&gt;&lt;/item&gt;&lt;/DIDL-Lite&gt;";
    let (renderer, _) = fake_renderer_saying("http://example.org/jazz", didl).await;
    let playing = read_state(&renderer, &playlist_stations()).await.unwrap();
    assert_eq!(playing.track, None);
}

#[tokio::test]
async fn resuming_a_stream_that_is_not_ours_loads_it_again() {
    // a stream that goes straight to the renderer has gone stale while paused
    let (renderer, actions) = fake_renderer("http://example.org/jazz").await;
    let msg = execute(
        Command::Resume,
        renderer,
        &playlist_stations(),
        Control { session: None },
        PcmOptions::default(),
    )
    .await;
    assert!(matches!(msg, Msg::Done(_)), "{msg:?}");
    assert!(
        actions
            .lock()
            .unwrap()
            .contains(&"SetAVTransportURI".to_string())
    );
}

#[tokio::test]
async fn pausing_only_pauses_the_renderer() {
    let (renderer, actions) = fake_renderer("http://example.org/jazz").await;
    let msg = execute(
        Command::Pause,
        renderer,
        &playlist_stations(),
        Control { session: None },
        PcmOptions::default(),
    )
    .await;
    assert!(matches!(msg, Msg::Done(_)));
    assert_eq!(*actions.lock().unwrap(), ["Pause"]);
}

#[tokio::test]
async fn a_switch_tells_the_renderer_the_next_address_of_the_same_stream() {
    let (renderer, actions) = fake_renderer("http://127.0.0.1:1/x.wav").await;
    let (events, _received) = tokio::sync::mpsc::unbounded_channel();
    let first = super::execute(
        Command::Play(served_station().await),
        renderer.clone(),
        &[],
        Control { session: None },
        quick(),
        &FormatCaps::new(),
        &events,
    )
    .await;
    let Msg::Playing { session, .. } = first else {
        panic!("expected playing: {first:?}");
    };
    let loaded = actions
        .lock()
        .unwrap()
        .iter()
        .filter(|a| a.as_str() == "SetAVTransportURI")
        .count();
    assert_eq!(loaded, 1);
    let second = super::execute(
        Command::Switch(served_station().await),
        renderer,
        &[],
        Control {
            session: Some(&session),
        },
        quick(),
        &FormatCaps::new(),
        &events,
    )
    .await;
    let Msg::Switched {
        heard_at,
        lag_samples,
        ..
    } = second
    else {
        panic!("expected a switch: {second:?}");
    };
    assert_eq!(lag_samples, 0, "nothing was measured: it is a guess");
    assert!(
        heard_at > std::time::Instant::now(),
        "the new station is heard later"
    );
    let actions = actions.lock().unwrap();
    let count = |name: &str| actions.iter().filter(|a| a.as_str() == name).count();
    assert_eq!(count("SetAVTransportURI"), 1, "the first address, once");
    // the first address has no query, and the next one is the same (see the relay's test)
    let first_meta = actions
        .iter()
        .find(|a| a.starts_with("meta="))
        .expect("the first metadata");
    assert!(first_meta.contains("/stream.wav</res>"), "{first_meta}");
    assert_eq!(
        count("SetNextAVTransportURI"),
        2,
        "the clearing at the start, and the next one for the new station: {actions:?}"
    );
    // the renderer was told the station and its logo, not a name of our own
    let told = actions
        .iter()
        .filter(|a| a.starts_with("meta="))
        .collect::<Vec<_>>();
    assert!(told.iter().all(|m| m.contains("Jazz FM")), "{told:?}");
    assert!(told.iter().all(|m| !m.contains("Cacofone")), "{told:?}");
}

#[tokio::test]
async fn a_switch_starts_the_new_station_afresh_so_the_renderer_shows_everything_right() {
    let (renderer, actions) = fake_renderer("http://127.0.0.1:1/x.wav").await;
    let (events, _received) = tokio::sync::mpsc::unbounded_channel();
    let options = PcmOptions {
        handoff: HandoffMode::FreshStart,
        ..quick()
    };
    let first = super::execute(
        Command::Play(served_station().await),
        renderer.clone(),
        &[],
        Control { session: None },
        options,
        &FormatCaps::new(),
        &events,
    )
    .await;
    let Msg::Playing { session, .. } = first else {
        panic!("expected playing: {first:?}");
    };
    let mut other = served_station().await;
    other.name = "Rock FM".to_string();
    other.logo = Some("http://example.org/rock.png".to_string());
    let second = super::execute(
        Command::Switch(other),
        renderer,
        &[],
        Control {
            session: Some(&session),
        },
        options,
        &FormatCaps::new(),
        &events,
    )
    .await;
    let Msg::Switched { heard_at, .. } = second else {
        panic!("expected a switch: {second:?}");
    };
    assert!(
        heard_at <= std::time::Instant::now(),
        "it plays when the renderer says it does"
    );
    let actions = actions.lock().unwrap();
    let count = |name: &str| actions.iter().filter(|a| a.as_str() == name).count();
    assert_eq!(count("SetAVTransportURI"), 2, "a start for each station");
    // each start clears what an earlier stream left; none sets a next stream
    assert_eq!(count("SetNextAVTransportURI"), 2, "and no next stream");
    let uris: Vec<_> = actions.iter().filter(|a| a.starts_with("uri=")).collect();
    assert!(
        uris[1].contains("/stream.wav?start="),
        "the same stream, under an address not loaded before: {uris:?}"
    );
    let told: Vec<_> = actions.iter().filter(|a| a.starts_with("meta=")).collect();
    assert!(told[1].contains("Rock FM"), "{told:?}");
    assert!(told[1].contains("rock.png"), "{told:?}");
    // the served test station is 16-bit/44.1 kHz, and is sent as it is
    assert!(told[1].contains("sampleFrequency=\"44100\""), "{told:?}");
    assert!(told[1].contains("bitsPerSample=\"16\""), "{told:?}");
}

#[tokio::test]
async fn a_speaker_set_to_direct_is_given_the_station_without_a_stream_of_ours() {
    let (renderer, actions) = fake_renderer("http://127.0.0.1:1/x.flac").await;
    let caps = FormatCaps::new();
    caps.set_playback(&renderer.uuid, crate::formats::Playback::Direct);
    let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
    // plain FLAC: the fake renderer lists audio/flac
    let mut station = served_station().await;
    station.container = Some("FLAC".to_string());
    let msg = super::execute(
        Command::Play(station.clone()),
        renderer,
        &[],
        Control { session: None },
        quick(),
        &caps,
        &events,
    )
    .await;
    let Msg::PlayingDirect { station_url, .. } = &msg else {
        panic!("expected a direct start: {msg:?}");
    };
    assert_eq!(station_url, &station.url);
    let actions = actions.lock().unwrap();
    assert!(
        actions.contains(&format!("uri={}", station.url)),
        "the renderer got the station's own address: {actions:?}"
    );
    assert!(received.try_recv().is_err(), "no buffer of ours is filling");
}

#[tokio::test]
async fn by_default_a_station_the_renderer_plays_itself_goes_through_this_computer() {
    let (renderer, _) = fake_renderer("http://127.0.0.1:1/x.flac").await;
    let (events, _received) = tokio::sync::mpsc::unbounded_channel();
    let mut station = served_station().await;
    station.container = Some("FLAC".to_string());
    let msg = super::execute(
        Command::Play(station),
        renderer,
        &[],
        Control { session: None },
        quick(),
        &FormatCaps::new(),
        &events,
    )
    .await;
    assert!(matches!(msg, Msg::Playing { .. }), "{msg:?}");
}

fn playlist_stations() -> Vec<Station> {
    vec![
        Station {
            name: "Jazz FM".into(),
            url: "http://example.org/jazz".into(),
            description: Some("16-bit/44.1 kHz | ~900 kbps".into()),
            container: Some("Ogg FLAC".into()),
            ..Station::default()
        },
        Station {
            name: "Rock FM".into(),
            url: "http://example.org/rock".into(),
            ..Station::default()
        },
    ]
}

#[tokio::test]
async fn a_station_on_the_renderer_is_known_by_its_own_address() {
    let renderer = renderer_playing("http://example.org/jazz").await;
    let playing = read_state(&renderer, &playlist_stations()).await.unwrap();
    assert_eq!(
        playing.station_url.as_deref(),
        Some("http://example.org/jazz")
    );
    assert_eq!(
        playing.quality.map(|q| q.to_string()).as_deref(),
        Some("16-bit/44.1 kHz | ~900 kbps")
    );
    assert_eq!(playing.container.as_deref(), Some("Ogg FLAC"));
}

fn temporary_playlist(text: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!(
        "streamer-player-check-{}-{:?}.m3u",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::write(&path, text).unwrap();
    path
}

#[tokio::test]
async fn a_check_records_what_it_finds_in_the_playlist_file() {
    let url = station().await;
    let original = format!(
        "#EXTM3U\n# my comment\n#EXTINF:-1 tvg-desc=\"24-bit/96 kHz | ~900 kbps\",Test Radio\n{url}\n#EXTINF:-1,Other\nhttp://127.0.0.1:1/none\n"
    );
    let path = temporary_playlist(&original);
    let station = playlist::parse_m3u(&original).unwrap().remove(0);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let options = CheckOptions {
        measure: None,
        jobs: 2,
    };

    let msg = run_check(vec![(1, station)], &path, &options, &tx).await;
    let Msg::Checked {
        updates,
        ok,
        failed,
        saved,
        detail,
    } = msg
    else {
        panic!("expected a result");
    };
    assert_eq!((ok, failed, saved), (1, 0, Ok(true)));
    // a single station: the answer in words (this fixture has an encoder tag only)
    let detail = check::summary(&detail.expect("one station: a detail"));
    assert!(detail.contains("16-bit/44.1 kHz, Ogg FLAC"), "{detail}");
    assert!(detail.contains("song information: none"), "{detail}");
    assert_eq!(updates.len(), 1);

    let written = std::fs::read_to_string(&path).unwrap();
    // the format is the real one (16-bit/44.1), the old bitrate stays, the rest is untouched
    assert!(
        written.contains("tvg-desc=\"16-bit/44.1 kHz | ~900 kbps\""),
        "{written}"
    );
    assert!(written.contains("x-container=\"Ogg FLAC\""));
    assert!(written.contains("x-status=\"ok\""));
    assert!(written.contains("# my comment\n"));
    assert!(
        written.contains("#EXTINF:-1,Other\nhttp://127.0.0.1:1/none\n"),
        "unchecked stations are not touched"
    );

    // a second check changes nothing but the date, so on the same day nothing is written
    let station = playlist::parse_m3u(&written).unwrap().remove(0);
    let msg = run_check(vec![(1, station)], &path, &options, &tx).await;
    let Msg::Checked { saved, .. } = msg else {
        panic!()
    };
    assert_eq!(saved, Ok(false));
    let _ = std::fs::remove_file(&path);
}

/// Checks one station of a playlist file, and returns the answer and the file afterwards.
async fn check_one(body: &'static [u8]) -> (Msg, String) {
    let url = station_serving(body).await;
    let original = format!("#EXTM3U\n#EXTINF:-1,Test Radio\n{url}\n");
    let path = temporary_playlist(&original);
    let station = playlist::parse_m3u(&original).unwrap().remove(0);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let options = CheckOptions {
        measure: None,
        jobs: 1,
    };
    let msg = run_check(vec![(1, station)], &path, &options, &tx).await;
    let written = std::fs::read_to_string(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    (msg, written)
}

fn detail_of(msg: Msg) -> String {
    match msg {
        Msg::Checked { detail, .. } => check::summary(&detail.expect("a detail")),
        other => panic!("expected a result, got {other:?}"),
    }
}

#[tokio::test]
async fn a_check_says_whether_the_stream_names_its_songs_and_what_one_is() {
    let songs: &'static [u8] = include_bytes!("../../../tests/fixtures/flac/songs.oga");
    let (msg, written) = check_one(songs).await;
    let detail = detail_of(msg);
    assert!(
        detail.contains("song information: yes (Three Days Grace - Break)"),
        "{detail}"
    );
    assert!(detail.starts_with("Test Radio: "));
    // and the playlist keeps the answer, a plain yes
    assert!(written.contains("x-track-info=\"yes\""), "{written}");
    assert!(
        !written.contains("Three Days Grace"),
        "an example would be out of date soon"
    );
}

#[tokio::test]
async fn a_check_of_a_stream_without_songs_says_none_and_records_no() {
    let (msg, written) = check_one(OGG_FLAC).await;
    assert!(detail_of(msg).contains("song information: none"));
    assert!(written.contains("x-track-info=\"no\""), "{written}");
}

#[tokio::test]
async fn a_kind_of_stream_that_is_not_looked_at_records_nothing_about_songs() {
    let plain: &'static [u8] = include_bytes!("../../../tests/fixtures/flac/tone440.flac");
    let (msg, written) = check_one(plain).await;
    assert!(detail_of(msg).contains("not checked for this kind"));
    assert!(!written.contains("x-track-info"), "{written}");
}

#[tokio::test]
async fn an_unreadable_playlist_is_reported_and_the_result_is_still_returned() {
    let url = station().await;
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let options = CheckOptions {
        measure: None,
        jobs: 1,
    };
    let station = Station {
        name: "T".into(),
        url,
        ..Station::default()
    };
    let missing = std::env::temp_dir().join("streamer-player-no-such-dir/none.m3u");
    let Msg::Checked { ok, saved, .. } =
        run_check(vec![(1, station)], &missing, &options, &tx).await
    else {
        panic!("expected a result");
    };
    assert_eq!(ok, 1);
    assert!(saved.is_err());
}
