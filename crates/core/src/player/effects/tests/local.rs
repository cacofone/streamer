//! A device of this computer, answered in the process: the same session and relay that feed a
//! speaker play to it, and what it receives is the station's samples, bit for bit.

use super::*;
use crate::budget::Budget;
use crate::renderer::LocalDevice;
use crate::stream::decode::PcmDecoder;
use crate::stream::pcm::OutputFormat;
use crate::stream::wavrelay::PipeHub;
use crate::upnp::{
    AvTransport, ConnectionManager, ControlError, LocalAnswer, LocalControl, RenderingControl,
};
use std::sync::Mutex;
use tokio::task::JoinHandle;

/// A sound card that is not there: it asks the relay for the stream when it is told to play,
/// and keeps what it is sent.
#[derive(Debug, Default)]
struct FakeCard {
    hub: PipeHub,
    /// How many times `Play` is taken and not carried out, at the start.
    refuses: usize,
    inner: Mutex<Inner>,
    received: Arc<Mutex<Vec<u8>>>,
}

#[derive(Debug, Default)]
struct Inner {
    uri: String,
    state: &'static str,
    reader: Option<JoinHandle<()>>,
    actions: Vec<String>,
    plays: usize,
}

fn reply(inner: &str) -> Result<Vec<u8>, ControlError> {
    Ok(format!(
        "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><u:R xmlns:u=\"x\">{inner}</u:R></s:Body></s:Envelope>"
    )
    .into_bytes())
}

/// What a sink does with the relay's address: connects through the pipe, and keeps what it is
/// sent, the WAV header first.
async fn read_stream(hub: PipeHub, url: String, received: Arc<Mutex<Vec<u8>>>) {
    let url = url::Url::parse(&url).unwrap();
    let target = match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_string(),
    };
    let mut pipe = hub.connect(&target).unwrap();
    let mut buffer = vec![0u8; 16 * 1024];
    loop {
        let n = pipe.read(&mut buffer).await.unwrap_or(0);
        if n == 0 {
            return;
        }
        received.lock().unwrap().extend_from_slice(&buffer[..n]);
    }
}

impl LocalControl for FakeCard {
    fn action<'a>(&'a self, name: &'a str, arguments: &'a str) -> LocalAnswer<'a> {
        Box::pin(async move {
            let mut inner = self.inner.lock().unwrap();
            inner.actions.push(name.to_string());
            match name {
                "GetProtocolInfo" => reply("<Source></Source><Sink>http-get:*:audio/wav:*</Sink>"),
                "SetAVTransportURI" => {
                    let start = arguments.find("<CurrentURI>").unwrap() + "<CurrentURI>".len();
                    let end = arguments.find("</CurrentURI>").unwrap();
                    inner.uri = arguments[start..end].to_string();
                    inner.state = "STOPPED";
                    reply("")
                }
                "Play" => {
                    inner.plays += 1;
                    if inner.state != "PLAYING" {
                        if inner.plays > self.refuses {
                            inner.state = "PLAYING";
                        }
                        let url = inner.uri.clone();
                        inner.reader = Some(tokio::spawn(read_stream(
                            self.hub.clone(),
                            url,
                            Arc::clone(&self.received),
                        )));
                    }
                    reply("")
                }
                "Pause" | "Stop" => {
                    inner.state = if name == "Stop" {
                        "STOPPED"
                    } else {
                        "PAUSED_PLAYBACK"
                    };
                    if let Some(reader) = inner.reader.take() {
                        reader.abort();
                    }
                    reply("")
                }
                "GetTransportInfo" => reply(&format!(
                    "<CurrentTransportState>{}</CurrentTransportState>",
                    inner.state
                )),
                "GetPositionInfo" => reply(&format!(
                    "<TrackURI>{}</TrackURI><RelTime>0:00:00</RelTime><TrackDuration>NOT_IMPLEMENTED</TrackDuration>",
                    inner.uri
                )),
                // the rest is not a thing that this card does
                _ => Err(ControlError::Fault {
                    code: 401,
                    description: "Invalid Action".into(),
                }),
            }
        })
    }
}

fn card_renderer(card: &Arc<FakeCard>) -> Renderer {
    card_with_modes(card, &[OutputFormat::SAFE])
}

fn card_with_modes(card: &Arc<FakeCard>, modes: &[OutputFormat]) -> Renderer {
    let handler: Arc<dyn LocalControl> = card.clone();
    Renderer {
        name: "Card".to_string(),
        model: None,
        uuid: "local-0000-0000".to_string(),
        address: "127.0.0.1".to_string(),
        location: "local:0000:0000".to_string(),
        transport: AvTransport::local(Arc::clone(&handler)),
        volume: Some(RenderingControl::local(Arc::clone(&handler))),
        connection: Some(ConnectionManager::local(handler)),
        local: Some(LocalDevice {
            modes: Arc::from(modes),
            pipes: card.hub.clone(),
        }),
    }
}

/// The fixture station as the samples that a 16-bit/44.1 kHz output must carry.
fn expected_audio() -> Vec<u8> {
    let mut decoder = PcmDecoder::new(std::io::Cursor::new(OGG_FLAC), None, Some("oga"), |_| {
        44_100
    })
    .unwrap();
    let mut bytes = Vec::new();
    while let Some(block) = decoder.next_block().unwrap() {
        OutputFormat::SAFE.encode(&block.samples, &mut bytes);
    }
    bytes
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// Waits until what the card received holds `wanted`, in a piece.
async fn wait_for_audio(card: &FakeCard, wanted: &[u8]) {
    for _ in 0..400 {
        if contains(&card.received.lock().unwrap(), wanted) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!(
        "the card did not receive the station's samples as they are ({} bytes arrived)",
        card.received.lock().unwrap().len()
    );
}

#[tokio::test]
async fn a_local_device_is_played_to_through_the_relay_and_gets_the_samples_unchanged() {
    let card = Arc::new(FakeCard::default());
    let renderer = card_renderer(&card);
    assert!(renderer.is_local());
    let station = served_station().await;
    let session = renderer
        .start_pcm(
            &station,
            &quick(),
            &FormatCaps::new(),
            Budget::start(),
            &|_| {},
            &|| {},
        )
        .await
        .expect("the session starts on a device of this computer");
    // the relay sends silence until the station has filled, then the station: all of the fixture,
    // in the same bytes that decoding it gives
    wait_for_audio(&card, &expected_audio()).await;
    // nothing comes before the WAV header: no HTTP head in a pipe
    assert_eq!(&card.received.lock().unwrap()[..4], b"RIFF");
    assert_eq!(session.format(), OutputFormat::SAFE);
    let actions = card.inner.lock().unwrap().actions.clone();
    assert!(
        actions.contains(&"GetProtocolInfo".to_string()),
        "{actions:?}"
    );
    assert!(
        actions.contains(&"SetAVTransportURI".to_string()),
        "{actions:?}"
    );
    assert!(actions.contains(&"Play".to_string()), "{actions:?}");
}

#[tokio::test]
async fn a_speaker_on_the_network_is_not_local() {
    let (renderer, _) = fake_renderer("http://127.0.0.1:1/x.flac").await;
    assert!(!renderer.is_local());
}

#[tokio::test]
async fn pause_stops_the_card_and_resume_starts_it_again_from_the_live_point() {
    let card = Arc::new(FakeCard::default());
    let renderer = card_renderer(&card);
    let session = renderer
        .start_pcm(
            &served_station().await,
            &quick(),
            &FormatCaps::new(),
            Budget::start(),
            &|_| {},
            &|| {},
        )
        .await
        .unwrap();
    wait_for_audio(&card, &expected_audio()).await;

    renderer.transport.pause().await.unwrap();
    assert_eq!(card.inner.lock().unwrap().state, "PAUSED_PLAYBACK");
    assert_eq!(
        renderer.transport.state().await.unwrap(),
        crate::upnp::TransportState::Paused
    );

    // a resume is a new start of the same stream under a fresh address
    let loaded_before = card
        .inner
        .lock()
        .unwrap()
        .actions
        .iter()
        .filter(|a| a.as_str() == "SetAVTransportURI")
        .count();
    let received_before = card.received.lock().unwrap().len();
    session.restart().await.unwrap();
    {
        let inner = card.inner.lock().unwrap();
        let loaded_after = inner
            .actions
            .iter()
            .filter(|a| a.as_str() == "SetAVTransportURI")
            .count();
        assert_eq!(loaded_after, loaded_before + 1);
        assert_eq!(inner.state, "PLAYING");
    }
    wait_more(&card, received_before).await;

    renderer.transport.stop().await.unwrap();
    assert_eq!(card.inner.lock().unwrap().state, "STOPPED");
}

/// Waits until the card has received more than `before` bytes.
async fn wait_more(card: &FakeCard, before: usize) {
    for _ in 0..400 {
        if card.received.lock().unwrap().len() > before {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the card received nothing more");
}

#[tokio::test]
async fn a_local_device_answers_a_fault_to_what_it_does_not_do() {
    let card = Arc::new(FakeCard::default());
    let renderer = card_renderer(&card);
    // `SetNextAVTransportURI` is not an action of the card: nothing may wait for it
    let meta = crate::upnp::StreamMeta {
        station: "Example Radio",
        logo: None,
        mime: None,
        track: None,
        audio: None,
    };
    let error = renderer
        .transport
        .set_next_stream_meta("http://127.0.0.1:1/x.wav", &meta)
        .await
        .unwrap_err();
    assert!(
        matches!(error, ControlError::Fault { code: 401, .. }),
        "{error:?}"
    );
}

fn mode(rate: u32, bits: u16) -> OutputFormat {
    OutputFormat { rate, bits }
}

async fn start_on(
    renderer: &Renderer,
    caps: &FormatCaps,
) -> Result<PcmSession, crate::renderer::PlayError> {
    renderer
        .start_pcm(
            &served_station().await,
            &quick(),
            caps,
            Budget::start(),
            &|_| {},
            &|| {},
        )
        .await
}

#[tokio::test]
async fn a_device_that_has_only_one_mode_is_sent_that_mode_and_the_station_is_converted() {
    let card = Arc::new(FakeCard::default());
    let renderer = card_with_modes(&card, &[mode(48_000, 16)]);
    // the fixture station is 16-bit/44.1 kHz
    let session = start_on(&renderer, &FormatCaps::new()).await.unwrap();
    assert_eq!(session.format(), mode(48_000, 16));
    for _ in 0..400 {
        if card.received.lock().unwrap().len() >= 44 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let received = card.received.lock().unwrap().clone();
    // the WAV header names the rate that the device opens
    assert_eq!(&received[24..28], &48_000u32.to_le_bytes());
    assert_eq!(&received[34..36], &16u16.to_le_bytes());
}

#[tokio::test]
async fn a_device_gets_a_station_as_it_is_when_it_has_that_mode() {
    let card = Arc::new(FakeCard::default());
    let headphones = [
        mode(48_000, 16),
        mode(44_100, 16),
        mode(96_000, 24),
        mode(48_000, 24),
    ];
    let renderer = card_with_modes(&card, &headphones);
    let session = start_on(&renderer, &FormatCaps::new()).await.unwrap();
    assert_eq!(session.format(), mode(44_100, 16));
    wait_for_audio(&card, &expected_audio()).await;
}

#[tokio::test]
async fn a_device_that_will_not_play_never_gets_a_lower_ceiling() {
    let card = Arc::new(FakeCard {
        refuses: 3,
        ..FakeCard::default()
    });
    let renderer = card_renderer(&card);
    let caps = FormatCaps::new();
    let result = renderer
        .start_pcm(
            &served_station().await,
            &quick(),
            &caps,
            Budget::start(),
            &|_| {},
            &|| {},
        )
        .await;
    // a speaker that refused would be tried at 16-bit/44.1 kHz and play, and 16/44.1 would be its
    // ceiling from then on; a device of this computer fails with what it said, and nothing is learned
    assert!(result.is_err());
    assert_eq!(caps.limit(&renderer.uuid), None);
    assert!(caps.take_changed().is_empty());
}

// The real handler and sink, against a card that only keeps what it is given.

mod card {
    use super::*;
    use crate::local::{Card, Mixer, Output, PcmOut, SinkError, UsbCard};
    use crate::renderer::local_renderer;

    #[derive(Debug, Default)]
    struct Record {
        /// How many handles of the card are open now: a real card can be opened once.
        open_now: usize,
        refused_as_busy: usize,
        opened: Vec<OutputFormat>,
        bytes: Vec<u8>,
        dropped: usize,
    }

    struct FakeOutput(Arc<Mutex<Record>>);

    struct FakePcm(Arc<Mutex<Record>>);

    impl Output for FakeOutput {
        fn open(&self, mode: OutputFormat) -> Result<Box<dyn PcmOut>, SinkError> {
            let mut record = self.0.lock().unwrap();
            if record.open_now > 0 {
                record.refused_as_busy += 1;
                return Err(SinkError("Device or resource busy".into()));
            }
            record.open_now += 1;
            record.opened.push(mode);
            Ok(Box::new(FakePcm(Arc::clone(&self.0))))
        }
    }

    impl Drop for FakePcm {
        fn drop(&mut self) {
            // a failed test must not turn into a second panic here, which would abort the run
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .open_now -= 1;
        }
    }

    impl PcmOut for FakePcm {
        fn write(&mut self, bytes: &[u8]) -> Result<(), SinkError> {
            // a real card takes a while to take what it is given
            std::thread::sleep(Duration::from_millis(40));
            self.0.lock().unwrap().bytes.extend_from_slice(bytes);
            Ok(())
        }
        fn drop_queued(&mut self) {
            self.0.lock().unwrap().dropped += 1;
        }
        fn queued_frames(&mut self) -> u64 {
            0
        }
    }

    /// A volume control of 16 steps, at step 8.
    struct FakeMixer(Mutex<u32>);

    impl Mixer for FakeMixer {
        fn steps(&self) -> u32 {
            16
        }
        fn get(&self) -> Result<u32, SinkError> {
            Ok(*self.0.lock().unwrap())
        }
        fn set(&self, step: u32) -> Result<(), SinkError> {
            *self.0.lock().unwrap() = step;
            Ok(())
        }
    }

    struct Setup {
        renderer: Renderer,
        record: Arc<Mutex<Record>>,
        mixer: Arc<FakeMixer>,
    }

    fn setup(modes: Vec<OutputFormat>) -> Setup {
        let record = Arc::new(Mutex::new(Record::default()));
        let mixer = Arc::new(FakeMixer(Mutex::new(8)));
        let usb = UsbCard {
            usb_id: "1234:5678".to_string(),
            number: 1,
            name: "Headphones".to_string(),
            modes,
            instance: 0,
        };
        let io = Card {
            output: Arc::new(FakeOutput(Arc::clone(&record))),
            mixer: Arc::clone(&mixer) as Arc<dyn Mixer>,
        };
        Setup {
            renderer: local_renderer(&usb, io),
            record,
            mixer,
        }
    }

    fn headphones_modes() -> Vec<OutputFormat> {
        vec![
            mode(96_000, 24),
            mode(48_000, 24),
            mode(48_000, 16),
            mode(44_100, 16),
        ]
    }

    async fn wait_for_bytes(record: &Mutex<Record>, wanted: &[u8]) {
        for _ in 0..400 {
            if contains(&record.lock().unwrap().bytes, wanted) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!(
            "the card was not given the samples ({} bytes arrived)",
            record.lock().unwrap().bytes.len()
        );
    }

    #[test]
    fn a_card_shows_no_address_and_a_speaker_shows_its_own() {
        let s = setup(headphones_modes());
        assert_eq!(s.renderer.place(), None);
        assert_eq!(s.renderer.location, "local:1234:5678");
        let mut speaker = s.renderer.clone();
        speaker.local = None;
        assert_eq!(speaker.place(), Some("127.0.0.1"));
    }

    #[tokio::test]
    async fn a_saved_card_that_is_not_plugged_in_is_not_found_and_is_not_asked_over_the_network() {
        let found = crate::renderer::fetch_renderer(
            "local:dead:beef",
            "local-dead-beef",
            Duration::from_millis(200),
        )
        .await;
        assert!(matches!(
            found,
            Err(crate::renderer::FetchRendererError::Unreachable)
        ));
    }

    #[tokio::test]
    async fn a_station_is_played_to_the_card_in_its_own_mode_bit_for_bit() {
        let s = setup(headphones_modes());
        assert_eq!(s.renderer.uuid, "local-1234-5678");
        let session = start_on(&s.renderer, &FormatCaps::new()).await.unwrap();
        assert_eq!(session.format(), mode(44_100, 16));
        wait_for_bytes(&s.record, &expected_audio()).await;
        assert_eq!(s.record.lock().unwrap().opened, vec![mode(44_100, 16)]);
        assert_eq!(
            s.renderer.transport.state().await.unwrap(),
            crate::upnp::TransportState::Playing
        );
    }

    #[tokio::test]
    async fn a_station_switch_waits_for_the_card_to_be_let_go_and_never_finds_it_busy() {
        let s = setup(headphones_modes());
        let session = start_on(&s.renderer, &FormatCaps::new()).await.unwrap();
        // the card has begun to be written to; what it gets is not this test's business
        for _ in 0..400 {
            if !s.record.lock().unwrap().bytes.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // stop and play at once, as a quick switch does: the card is still being written to
        for _ in 0..3 {
            s.renderer.transport.stop().await.unwrap();
            s.renderer.transport.play().await.unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        for _ in 0..400 {
            if s.record.lock().unwrap().opened.len() >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        drop(session);
        let record = s.record.lock().unwrap();
        assert_eq!(record.refused_as_busy, 0);
        assert!(record.opened.len() >= 2, "{:?}", record.opened);
    }

    #[tokio::test]
    async fn sixteen_bits_are_written_into_a_24_bit_mode_with_zeros_under_them() {
        let s = setup(vec![mode(44_100, 24)]);
        let session = start_on(&s.renderer, &FormatCaps::new()).await.unwrap();
        // the station is 16-bit/44.1 and the card has 24-bit/44.1 only: it is taken as it is
        assert_eq!(session.format(), mode(44_100, 16));
        let mut widened = Vec::new();
        for sample in expected_audio().chunks_exact(2) {
            widened.extend_from_slice(&[0, sample[0], sample[1]]);
        }
        wait_for_bytes(&s.record, &widened).await;
        assert_eq!(s.record.lock().unwrap().opened, vec![mode(44_100, 24)]);
    }

    #[tokio::test]
    async fn pause_drops_what_the_card_holds_and_stop_ends_the_stream() {
        let s = setup(headphones_modes());
        // the session is held: the relay ends with it
        let _session = start_on(&s.renderer, &FormatCaps::new()).await.unwrap();
        wait_for_bytes(&s.record, &expected_audio()).await;
        s.renderer.transport.pause().await.unwrap();
        for _ in 0..400 {
            if s.record.lock().unwrap().dropped > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(s.record.lock().unwrap().dropped > 0);
        assert_eq!(
            s.renderer.transport.state().await.unwrap(),
            crate::upnp::TransportState::Paused
        );
        s.renderer.transport.stop().await.unwrap();
        assert_eq!(
            s.renderer.transport.state().await.unwrap(),
            crate::upnp::TransportState::Stopped
        );
    }

    #[tokio::test]
    async fn six_presses_of_volume_up_move_six_steps_though_a_step_is_over_six_percent() {
        use crate::upnp::VolumeChange;
        let s = setup(headphones_modes());
        let volume = s.renderer.volume.clone().unwrap();
        assert_eq!(volume.volume().await.unwrap(), 53);
        for _ in 0..6 {
            volume.change_volume(VolumeChange::Step(1)).await.unwrap();
        }
        assert_eq!(s.mixer.get().unwrap(), 14);
        volume.change_volume(VolumeChange::Set(0)).await.unwrap();
        assert_eq!(s.mixer.get().unwrap(), 0);
    }

    #[tokio::test]
    async fn mute_sets_the_volume_to_zero_and_unmute_gives_the_level_back() {
        let s = setup(headphones_modes());
        let volume = s.renderer.volume.clone().unwrap();
        volume.set_muted(true).await.unwrap();
        assert!(volume.muted().await.unwrap());
        assert_eq!(s.mixer.get().unwrap(), 0);
        volume.set_muted(false).await.unwrap();
        assert!(!volume.muted().await.unwrap());
        assert_eq!(s.mixer.get().unwrap(), 8);
    }
}
