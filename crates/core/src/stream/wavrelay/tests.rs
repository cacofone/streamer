use super::*;
use crate::stream::fifo::Chunk;
use crate::stream::live::LiveConfig;
use tokio::net::{TcpListener, TcpStream};

const FORMAT: OutputFormat = OutputFormat {
    rate: 48_000,
    bits: 16,
};

fn live() -> Live {
    let live = Live::detached(LiveConfig::new(FORMAT, Duration::from_millis(100)));
    live.note_audio();
    live
}

/// A chunk of 10 ms whose every byte is `tag`.
fn chunk(tag: u8) -> Chunk {
    Chunk {
        bytes: vec![tag; FORMAT.bytes_for(Duration::from_millis(10))],
        duration: Duration::from_millis(10),
        track: None,
    }
}

async fn fill(live: &Live, tag: u8, count: usize) {
    for _ in 0..count {
        live.fifo().push(chunk(tag), Duration::from_secs(60)).await;
    }
}

async fn relay(first: Live, options: RelayOptions) -> PcmRelay {
    PcmRelay::start_on("127.0.0.1".parse().unwrap(), Arc::new(first), options)
        .await
        .unwrap()
}

fn options() -> RelayOptions {
    RelayOptions {
        port: 0,
        silence_after: Duration::from_millis(250),
        ready_limit: Duration::from_secs(3),
        ..RelayOptions::default()
    }
}

async fn connect(relay: &PcmRelay) -> TcpStream {
    let address = relay.url().trim_start_matches("http://");
    let address = address.split('/').next().unwrap();
    let mut socket = TcpStream::connect(address).await.unwrap();
    socket
        .write_all(format!("GET {STREAM_PATH} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes())
        .await
        .unwrap();
    socket
}

/// Reads the response head and the 44-byte WAV header.
async fn read_head(socket: &mut TcpStream) -> String {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        socket.read_exact(&mut byte).await.unwrap();
        head.push(byte[0]);
    }
    let mut wav = [0u8; 44];
    socket.read_exact(&mut wav).await.unwrap();
    assert_eq!(&wav[0..4], b"RIFF");
    assert_eq!(&wav[40..44], &u32::MAX.to_le_bytes());
    String::from_utf8(head).unwrap()
}

async fn read_bytes(socket: &mut TcpStream, n: usize) -> Vec<u8> {
    let mut data = vec![0; n];
    tokio::time::timeout(Duration::from_secs(5), socket.read_exact(&mut data))
        .await
        .unwrap()
        .unwrap();
    data
}

#[tokio::test]
async fn the_stream_is_served_under_the_type_the_renderer_lists() {
    let first = live();
    fill(&first, 1, 20).await;
    let relay = relay(
        first,
        RelayOptions {
            mime: "audio/x-wav",
            ..options()
        },
    )
    .await;
    let mut socket = connect(&relay).await;
    let head = read_head(&mut socket).await;
    assert!(head.contains("Content-Type: audio/x-wav"), "{head}");
}

#[tokio::test]
async fn a_renderer_gets_a_wav_header_without_a_length_and_then_the_audio() {
    let first = live();
    fill(&first, 1, 20).await;
    let relay = relay(first, options()).await;
    let mut socket = connect(&relay).await;
    let head = read_head(&mut socket).await;
    assert!(head.starts_with("HTTP/1.0 200"), "{head}");
    assert!(head.contains("Content-Type: audio/wav"));
    assert!(!head.to_lowercase().contains("content-length"));
    let audio = read_bytes(&mut socket, 960).await;
    assert!(audio.iter().all(|b| *b == 1));
    assert_eq!(relay.meter().connections(), 1);
}

fn tagged(tag: u8, title: &str) -> Chunk {
    Chunk {
        track: Some(Arc::new(TrackInfo {
            title: Some(title.to_string()),
            ..TrackInfo::default()
        })),
        ..chunk(tag)
    }
}

#[tokio::test]
async fn a_station_without_songs_clears_the_song_of_the_one_before_it() {
    let first = live();
    first
        .fifo()
        .push(tagged(1, "Old Song"), Duration::from_secs(60))
        .await;
    fill(&first, 1, 20).await;
    let relay = relay(first, options()).await;
    let mut socket = connect(&relay).await;
    read_head(&mut socket).await;
    read_bytes(&mut socket, 1920 * 3).await;
    assert_eq!(
        relay
            .track_at(Duration::from_millis(5))
            .unwrap()
            .title
            .as_deref(),
        Some("Old Song")
    );
    // a station that names no song takes its place
    let second = live();
    fill(&second, 2, 20).await;
    relay.splice(Arc::new(second), Duration::from_secs(3)).await;
    let mut data = Vec::new();
    while !data.contains(&2) {
        data.extend(read_bytes(&mut socket, 1920).await);
    }
    assert!(
        relay.track().is_none(),
        "the old song is not the new station's"
    );
    let now = relay.sent();
    assert!(relay.track_at(now).is_none());
    // the audio that was sent before the splice still has its song
    assert_eq!(
        relay
            .track_at(Duration::from_millis(5))
            .unwrap()
            .title
            .as_deref(),
        Some("Old Song"),
        "for a renderer that still plays it"
    );
}

#[tokio::test]
async fn a_song_is_the_one_of_the_audio_at_that_point_not_of_what_was_sent_last() {
    let first = live();
    first
        .fifo()
        .push(tagged(1, "One"), Duration::from_secs(60))
        .await;
    fill(&first, 1, 9).await;
    // the second song begins after 100 ms of audio
    first
        .fifo()
        .push(tagged(1, "Two"), Duration::from_secs(60))
        .await;
    fill(&first, 1, 10).await;
    let relay = relay(first, options()).await;
    let mut socket = connect(&relay).await;
    read_head(&mut socket).await;
    read_bytes(&mut socket, 1920 * 20).await;
    let title = |ms| {
        relay
            .track_at(Duration::from_millis(ms))
            .and_then(|t| t.title)
    };
    assert_eq!(title(50).as_deref(), Some("One"));
    assert_eq!(title(100).as_deref(), Some("Two"));
    assert_eq!(relay.track().unwrap().title.as_deref(), Some("Two"));
}

/// A connection to this address of the relay (`?next=1` and so on).
async fn connect_to(relay: &PcmRelay, address: &str) -> TcpStream {
    let host = relay.url().trim_start_matches("http://");
    let host = host.split('/').next().unwrap();
    let mut socket = TcpStream::connect(host).await.unwrap();
    let target = address.trim_start_matches("http://");
    let target = &target[target.find('/').unwrap()..];
    socket
        .write_all(format!("GET {target} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes())
        .await
        .unwrap();
    socket
}

#[tokio::test]
async fn a_hand_off_to_another_station_ends_the_connection_and_the_next_one_goes_on_with_it() {
    let first = live();
    first
        .fifo()
        .push(tagged(1, "Old Song"), Duration::from_secs(60))
        .await;
    fill(&first, 1, 20).await;
    let relay = relay(first, options()).await;
    let mut old = connect(&relay).await;
    read_head(&mut old).await;
    read_bytes(&mut old, 1920).await;
    // the renderer is told the next address, and asks for it at once
    let next = relay.prepare_handoff(Cut::Now);
    assert_eq!(
        next,
        relay.url(),
        "the same address: the format stays known"
    );
    let mut new = connect_to(&relay, &next).await;
    // it is held back: nothing is answered while the old stream plays
    let mut byte = [0u8; 1];
    assert!(
        tokio::time::timeout(Duration::from_millis(300), new.read(&mut byte))
            .await
            .is_err(),
        "the next stream waits for the old one to end"
    );
    let second = live();
    fill(&second, 2, 20).await;
    let spliced = relay.splice(Arc::new(second), Duration::from_secs(3)).await;
    assert!(spliced.sent >= Duration::from_millis(10));
    // the old connection ends (the rest of what it was sent first)
    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(3), old.read_to_end(&mut rest))
        .await
        .unwrap()
        .unwrap();
    // the old station's audio, and silence once it ran dry: nothing of the new one
    assert!(rest.iter().all(|b| *b <= 1), "only the old station");
    // the next one is let in, with its own header, and plays the new station
    read_head(&mut new).await;
    let audio = read_bytes(&mut new, 1920).await;
    assert!(audio.iter().all(|b| *b == 2), "{audio:?}");
    assert_eq!(relay.meter().connections(), 2);
    assert!(relay.meter().continued());
    assert!(!relay.handoff_pending());
    // the song of the old station does not follow the stream into the new one
    assert!(relay.track().is_none());
    assert_eq!(
        relay
            .track_at(Duration::from_millis(5))
            .unwrap()
            .title
            .as_deref(),
        Some("Old Song"),
        "for the audio that was sent before"
    );
}

#[tokio::test]
async fn a_hand_off_at_a_song_ends_the_connection_where_the_song_begins() {
    let first = live();
    fill(&first, 1, 10).await;
    let relay = relay(first, options()).await;
    let mut old = connect(&relay).await;
    read_head(&mut old).await;
    read_bytes(&mut old, 1920 * 10).await;
    // the next song is announced while the stream plays, and then it arrives
    let song = TrackInfo {
        title: Some("Two".to_string()),
        ..TrackInfo::default()
    };
    let next = relay.prepare_handoff(Cut::Track(song));
    let live = relay.current();
    live.fifo()
        .push(tagged(5, "Two"), Duration::from_secs(60))
        .await;
    fill(&live, 5, 10).await;
    // the old connection ends where the song begins, and sends nothing of it
    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(3), old.read_to_end(&mut rest))
        .await
        .unwrap()
        .unwrap();
    assert!(rest.iter().all(|b| *b <= 1), "nothing of the second song");
    // the renderer asks for the next stream after the old one has ended: it is still the
    // successor, and starts with the first block of the song
    let mut new = connect_to(&relay, &next).await;
    read_head(&mut new).await;
    let audio = read_bytes(&mut new, 1920).await;
    assert!(audio.iter().all(|b| *b == 5));
    // the song is placed on one clock that goes on over the two connections
    assert_eq!(
        relay
            .track_at(relay.timeline())
            .and_then(|t| t.title)
            .as_deref(),
        Some("Two")
    );
}

#[tokio::test]
async fn a_renderer_that_asks_for_the_stream_again_by_itself_is_not_cut_at_the_song() {
    let first = live();
    fill(&first, 1, 5).await;
    let relay = relay(first, options()).await;
    let mut old = connect(&relay).await;
    read_head(&mut old).await;
    read_bytes(&mut old, 1920 * 5).await;
    // the next song is announced, but the renderer drops its connection and comes back
    relay.prepare_handoff(Cut::Track(TrackInfo {
        title: Some("Two".to_string()),
        ..TrackInfo::default()
    }));
    drop(old);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut again = connect(&relay).await;
    read_head(&mut again).await;
    assert!(!relay.handoff_pending(), "it was made moot");
    assert_eq!(relay.handoffs_dropped(), 1);
    // the new connection is not ended where the song begins: it plays through
    let live = relay.current();
    live.fifo()
        .push(tagged(5, "Two"), Duration::from_secs(60))
        .await;
    fill(&live, 5, 10).await;
    let mut data = Vec::new();
    while !data.contains(&5) {
        data.extend(read_bytes(&mut again, 1920).await);
    }
    data.extend(read_bytes(&mut again, 1920 * 3).await);
    assert!(data.iter().filter(|b| **b == 5).count() >= 1920 * 3);
}

#[tokio::test]
async fn a_next_address_that_was_replaced_is_answered_gone() {
    let first = live();
    fill(&first, 1, 20).await;
    let relay = relay(first, options()).await;
    let mut old = connect(&relay).await;
    read_head(&mut old).await;
    let stale = relay.prepare_handoff(Cut::Now);
    let mut waiting = connect_to(&relay, &stale).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    // another hand-off is announced: the first one will not happen
    relay.prepare_handoff(Cut::Now);
    let mut answer = String::new();
    tokio::time::timeout(Duration::from_secs(3), waiting.read_to_string(&mut answer))
        .await
        .unwrap()
        .unwrap();
    assert!(answer.starts_with("HTTP/1.0 410"), "{answer}");
    // and one that was given up is not waited for either
    relay.cancel_handoff();
    assert!(!relay.handoff_pending());
}

#[tokio::test]
async fn the_address_does_not_change_when_the_station_does() {
    let first = live();
    fill(&first, 1, 20).await;
    let relay = relay(first, options()).await;
    let url = relay.url().to_string();
    let mut socket = connect(&relay).await;
    read_head(&mut socket).await;
    let second = live();
    fill(&second, 2, 20).await;
    relay.splice(Arc::new(second), Duration::from_secs(3)).await;
    assert_eq!(relay.url(), url);
}

#[tokio::test]
async fn a_splice_goes_over_to_the_new_station_on_the_same_connection() {
    let first = live();
    fill(&first, 1, 20).await;
    let relay = relay(first, options()).await;
    let mut socket = connect(&relay).await;
    read_head(&mut socket).await;
    // the renderer takes a little, and the relay waits on it
    read_bytes(&mut socket, 960).await;
    let second = live();
    fill(&second, 2, 20).await;
    let spliced = relay.splice(Arc::new(second), Duration::from_secs(3)).await;
    assert!(spliced.sent >= Duration::from_millis(10));
    // from the splice on, only the new station comes, whole blocks of it
    let mut data = Vec::new();
    while !data.contains(&2) {
        data.extend(read_bytes(&mut socket, 960).await);
    }
    let first_new = data.iter().position(|b| *b == 2).unwrap();
    assert_eq!(first_new % 960, 0, "at a block boundary");
    assert!(data[first_new..].iter().all(|b| *b == 2));
    assert_eq!(relay.meter().connections(), 1, "the connection was kept");
}

#[tokio::test]
async fn a_quiet_station_gets_silence_and_the_connection_stays_open() {
    let first = live();
    fill(&first, 1, 10).await;
    let relay = relay(first, options()).await;
    let mut socket = connect(&relay).await;
    read_head(&mut socket).await;
    read_bytes(&mut socket, FORMAT.bytes_for(Duration::from_millis(100))).await;
    // nothing more comes: after a while the renderer is sent silence
    let silence = read_bytes(&mut socket, 960).await;
    assert!(silence.iter().all(|b| *b == 0));
    assert!(relay.silence_sent() > Duration::ZERO);
    assert!(relay.is_connected());
}

#[tokio::test]
async fn a_new_connection_starts_from_what_is_live_not_from_what_waited() {
    let first = live();
    fill(&first, 1, 20).await;
    let relay = relay(first, options()).await;
    let mut old = connect(&relay).await;
    read_head(&mut old).await;
    // the renderer stops reading; old audio piles up for it
    drop(old);
    tokio::time::sleep(Duration::from_millis(200)).await;
    fill(&relay.current(), 7, 50).await;
    let mut socket = connect(&relay).await;
    read_head(&mut socket).await;
    // the waiting audio was dropped when the new connection started; what comes is what
    // arrives after it
    let live = relay.current();
    tokio::spawn(async move {
        loop {
            live.fifo().push(chunk(9), Duration::from_secs(60)).await;
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    let audio = read_bytes(&mut socket, 960).await;
    assert!(audio.iter().all(|b| *b == 9), "{audio:?}");
    assert_eq!(relay.meter().connections(), 2);
}

#[tokio::test]
async fn head_answers_with_headers_only_and_another_path_is_not_found() {
    let relay = relay(live(), options()).await;
    let address = relay
        .url()
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap()
        .to_string();
    let mut socket = TcpStream::connect(&address).await.unwrap();
    socket
        .write_all(format!("HEAD {STREAM_PATH} HTTP/1.1\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut answer = String::new();
    socket.read_to_string(&mut answer).await.unwrap();
    assert!(answer.starts_with("HTTP/1.0 200"));
    assert!(answer.ends_with("\r\n\r\n"), "no body");
    let mut socket = TcpStream::connect(&address).await.unwrap();
    socket
        .write_all(b"GET /other HTTP/1.1\r\n\r\n")
        .await
        .unwrap();
    let mut answer = String::new();
    socket.read_to_string(&mut answer).await.unwrap();
    assert!(answer.starts_with("HTTP/1.0 404"));
}

#[tokio::test]
async fn a_range_request_is_answered_as_a_plain_one() {
    let first = live();
    fill(&first, 1, 20).await;
    let relay = relay(first, options()).await;
    let address = relay
        .url()
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap()
        .to_string();
    let mut socket = TcpStream::connect(&address).await.unwrap();
    socket
        .write_all(format!("GET {STREAM_PATH} HTTP/1.1\r\nRange: bytes=0-\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let head = read_head(&mut socket).await;
    assert!(head.starts_with("HTTP/1.0 200"), "{head}");
}

#[tokio::test]
async fn the_port_is_fixed_unless_it_is_taken() {
    let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = taken.local_addr().unwrap().port();
    let relay = relay(live(), RelayOptions { port, ..options() }).await;
    assert!(
        !relay.url().contains(&format!(":{port}/")),
        "{}",
        relay.url()
    );
}

#[tokio::test]
async fn a_stream_served_at_once_is_silent_until_the_station_has_filled_and_then_the_station() {
    let first = Arc::new(live());
    let relay = PcmRelay::start_on(
        "127.0.0.1".parse().unwrap(),
        Arc::clone(&first),
        RelayOptions {
            silence_first: true,
            ..options()
        },
    )
    .await
    .unwrap();
    let mut socket = connect(&relay).await;
    // the header comes although the buffer is empty
    read_head(&mut socket).await;
    let silence = read_bytes(&mut socket, 960).await;
    assert!(silence.iter().all(|b| *b == 0), "silence, not the station");
    // a part of the prefill is not enough: still silence
    fill(&first, 7, 5).await;
    let still = read_bytes(&mut socket, 960).await;
    assert!(still.iter().all(|b| *b == 0));
    // the prefill is reached: the station follows in the same stream
    fill(&first, 7, 20).await;
    let mut heard = false;
    // the silence that was sent ahead is read first
    for _ in 0..2000 {
        let bytes = read_bytes(&mut socket, 960).await;
        if bytes.contains(&7) {
            heard = true;
            break;
        }
    }
    assert!(heard, "the station was never sent");
    assert_eq!(relay.meter().connections(), 1, "one connection all the way");
}

// A pipe in memory carries the same stream as a socket does, with no HTTP head before it.

fn piped(first: Live, hub: &PipeHub) -> PcmRelay {
    PcmRelay::start_pipe(hub, Arc::new(first), options()).unwrap()
}

async fn read_wav_header(pipe: &mut tokio::io::DuplexStream) {
    let mut wav = [0u8; 44];
    tokio::time::timeout(Duration::from_secs(5), pipe.read_exact(&mut wav))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&wav[0..4], b"RIFF");
}

#[tokio::test]
async fn a_pipe_gets_the_wav_header_and_then_the_audio_with_nothing_before_them() {
    let first = live();
    fill(&first, 1, 20).await;
    let hub = PipeHub::new();
    let relay = piped(first, &hub);
    assert_eq!(relay.url(), "pipe://local/stream.wav");
    let mut pipe = hub.connect(STREAM_PATH).unwrap();
    read_wav_header(&mut pipe).await;
    let mut audio = vec![0u8; 960];
    pipe.read_exact(&mut audio).await.unwrap();
    assert!(audio.iter().all(|b| *b == 1));
    assert_eq!(relay.meter().connections(), 1);
    assert!(relay.is_connected());
}

#[tokio::test]
async fn a_pipe_is_served_again_under_a_new_address_and_the_old_connection_is_noticed_gone() {
    let first = live();
    fill(&first, 1, 40).await;
    let hub = PipeHub::new();
    let relay = piped(first, &hub);
    let mut one = hub.connect(STREAM_PATH).unwrap();
    read_wav_header(&mut one).await;
    drop(one);
    // the relay sees the device go, as it sees a speaker close its socket
    for _ in 0..40 {
        if !relay.is_connected() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!relay.is_connected());
    // the next start is a new connection, under an address with a query
    let mut two = hub.connect(&format!("{STREAM_PATH}?start=2")).unwrap();
    read_wav_header(&mut two).await;
    assert_eq!(relay.meter().connections(), 2);
}

#[tokio::test]
async fn a_pipe_goes_over_to_a_new_station_on_the_same_connection() {
    let first = live();
    fill(&first, 1, 20).await;
    let hub = PipeHub::new();
    let relay = piped(first, &hub);
    let mut pipe = hub.connect(STREAM_PATH).unwrap();
    read_wav_header(&mut pipe).await;
    let second = live();
    fill(&second, 2, 20).await;
    relay.splice(Arc::new(second), Duration::from_secs(3)).await;
    // after the splice, the audio on the same pipe is the new station's
    let mut seen_two = false;
    for _ in 0..100 {
        let mut chunk = vec![0u8; 960];
        pipe.read_exact(&mut chunk).await.unwrap();
        if chunk.iter().all(|b| *b == 2) {
            seen_two = true;
            break;
        }
    }
    assert!(seen_two);
    assert_eq!(relay.meter().connections(), 1);
}

#[tokio::test]
async fn a_pipe_cannot_be_opened_before_a_relay_serves_it_or_after_it_has_gone() {
    let hub = PipeHub::new();
    assert!(hub.connect(STREAM_PATH).is_err());
    let relay = piped(live(), &hub);
    drop(relay);
    tokio::time::sleep(Duration::from_millis(50)).await;
    // the connection is made but nobody serves it: it ends at once
    if let Ok(mut pipe) = hub.connect(STREAM_PATH) {
        let mut byte = [0u8; 1];
        let read = tokio::time::timeout(Duration::from_secs(2), pipe.read(&mut byte)).await;
        assert!(matches!(read, Ok(Ok(0) | Err(_))), "{read:?}");
    }
}

/// A chunk of 100 ms whose every byte is `tag`.
fn block(tag: u8) -> Chunk {
    Chunk {
        bytes: vec![tag; FORMAT.bytes_for(Duration::from_millis(100))],
        duration: Duration::from_millis(100),
        track: None,
    }
}

#[tokio::test]
async fn a_paused_stream_feeds_silence_and_resumes_from_the_oldest_block_that_is_left() {
    // the example of P2/P3 with blocks of 100 ms and a buffer of 500 ms: at the pause it holds
    // 1 2 3 4 5; two blocks later 3 4 5 6 7, and resume plays 3 first
    let room = Duration::from_millis(500);
    let first =
        Live::detached(LiveConfig::new(FORMAT, Duration::from_millis(100)).with_capacity(room));
    first.note_audio();
    for tag in 1..=5 {
        first.fifo().push(block(tag), room).await;
    }
    first.pause();
    first.fifo().push(block(6), room).await;
    first.fifo().push(block(7), room).await;
    let relay = relay(first, options()).await;
    let mut socket = connect(&relay).await;
    read_head(&mut socket).await;
    // paused: the connection is kept and gets silence, not the station
    let silence = read_bytes(&mut socket, 40_000).await;
    assert!(silence.iter().all(|b| *b == 0), "silence while paused");
    assert!(relay.is_connected());
    relay.current().resume();
    let mut first_sound = None;
    for _ in 0..40 {
        let data = read_bytes(&mut socket, 9_600).await;
        if let Some(byte) = data.iter().find(|b| **b != 0) {
            first_sound = Some(*byte);
            break;
        }
    }
    assert_eq!(
        first_sound,
        Some(3),
        "the oldest block that is left comes first"
    );
}

async fn raw(relay: &PcmRelay, request: &[u8]) -> Vec<u8> {
    let address = relay.url().trim_start_matches("http://");
    let address = address.split('/').next().unwrap();
    let mut socket = TcpStream::connect(address).await.unwrap();
    socket.write_all(request).await.unwrap();
    let mut answer = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(3), socket.read_to_end(&mut answer)).await;
    answer
}

#[tokio::test]
async fn a_method_that_is_not_get_or_head_is_not_allowed() {
    let relay = relay(live(), options()).await;
    let answer = raw(&relay, b"POST /stream.wav HTTP/1.1\r\nHost: x\r\n\r\n").await;
    assert!(String::from_utf8_lossy(&answer).starts_with("HTTP/1.0 405"));
}

#[tokio::test]
async fn a_request_that_never_ends_is_dropped_without_an_answer() {
    let relay = relay(live(), options()).await;
    let answer = raw(&relay, &vec![b'x'; 64 * 1024]).await;
    assert!(answer.is_empty());
}

#[tokio::test]
async fn the_relay_can_listen_on_an_ipv6_address() {
    let first = live();
    let relay = PcmRelay::start_on("::1".parse().unwrap(), Arc::new(first), options()).await;
    // a computer without IPv6 on its loopback cannot try this
    if let Ok(relay) = relay {
        assert!(relay.url().starts_with("http://[::1]:"), "{}", relay.url());
    }
}

#[tokio::test]
async fn a_renderer_that_hangs_up_before_it_asked_is_let_go() {
    let relay = relay(live(), options()).await;
    let address = relay.url().trim_start_matches("http://");
    let address = address.split('/').next().unwrap();
    let mut socket = TcpStream::connect(address).await.unwrap();
    socket.shutdown().await.unwrap();
    let mut answer = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(3), socket.read_to_end(&mut answer)).await;
    // whatever it says to a request that is not one, the relay goes on and answers the next one
    assert!(!String::from_utf8_lossy(&answer).contains("200 OK"));
    let mut next = connect(&relay).await;
    read_head(&mut next).await;
}
