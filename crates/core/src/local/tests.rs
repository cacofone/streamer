use super::*;
use crate::stream::pcm::OutputFormat;

const HEADPHONES: &str = include_str!("../../tests/fixtures/asound/headphones_stream0.txt");
const DOCK: &str = include_str!("../../tests/fixtures/asound/dock_stream0.txt");
const CONTINUOUS: &str = include_str!("../../tests/fixtures/asound/continuous_stream0.txt");
const CARDS: &str = include_str!("../../tests/fixtures/asound/cards.txt");

fn mode(rate: u32, bits: u16) -> OutputFormat {
    OutputFormat { rate, bits }
}

#[test]
fn the_modes_of_the_headphones_are_read_as_measured() {
    let modes = probe::parse_stream0(HEADPHONES);
    assert_eq!(
        modes,
        vec![
            mode(96_000, 24),
            mode(48_000, 24),
            mode(48_000, 16),
            mode(44_100, 16),
            mode(32_000, 16),
            mode(22_050, 16),
            mode(16_000, 16),
            mode(8_000, 16),
        ]
    );
}

#[test]
fn only_the_stereo_interface_of_a_dock_counts() {
    assert_eq!(probe::parse_stream0(DOCK), vec![mode(48_000, 16)]);
}

#[test]
fn a_range_of_rates_gives_the_standard_rates_inside_it_and_four_byte_formats_are_left_out() {
    let modes = probe::parse_stream0(CONTINUOUS);
    // S32_LE is not written yet: S16_LE and S24_3LE at every standard rate from 44.1 to 192 kHz
    assert_eq!(modes.len(), 12);
    assert!(modes.contains(&mode(192_000, 24)));
    assert!(modes.contains(&mode(44_100, 16)));
    assert!(!modes.iter().any(|m| m.rate < 44_100));
}

#[test]
fn a_capture_mode_is_not_a_playback_mode_even_when_it_is_stereo() {
    let text = format!(
        "{HEADPHONES}  Interface 3\n    Altset 1\n    Format: S16_LE\n    Channels: 2\n    Rates: 192000\n"
    );
    // the extra interface follows the capture section of the headphones
    assert!(!probe::parse_stream0(&text).contains(&mode(192_000, 16)));
}

#[test]
fn text_that_is_not_a_list_of_modes_gives_none() {
    assert!(probe::parse_stream0("").is_empty());
    assert!(probe::parse_stream0("Playback:\n  Rates: nonsense\n").is_empty());
    assert!(
        probe::parse_stream0("Capture:\n  Channels: 2\n  Format: S16_LE\n  Rates: 48000\n")
            .is_empty()
    );
}

#[test]
fn the_list_of_cards_gives_number_id_and_name() {
    let cards = probe::parse_cards(CARDS);
    assert_eq!(cards.len(), 4);
    assert_eq!(
        cards[3],
        (4, "USB_1".to_string(), "USB Headphones".to_string())
    );
    assert_eq!(cards[0].2, "HD-Audio Generic");
}

/// The cards of the fixtures, without a disk.
struct Fixed(Vec<RawCard>);

impl CardSource for Fixed {
    fn cards(&self) -> Vec<RawCard> {
        self.0.clone()
    }
}

fn raw(number: u32, id: &str, name: &str, usb_id: Option<&str>, streams: Option<&str>) -> RawCard {
    RawCard {
        number,
        id: id.to_string(),
        name: name.to_string(),
        usb_id: usb_id.map(str::to_string),
        usb_bus: None,
        streams: streams.map(str::to_string),
    }
}

#[test]
fn only_usb_cards_that_play_stereo_are_listed_and_they_are_found_by_their_usb_id() {
    let source = Fixed(vec![
        raw(0, "Generic", "HD-Audio Generic", None, None),
        raw(1, "USB", "ThinkPad dock", Some("17e9:6015"), Some(DOCK)),
        raw(
            4,
            "USB_1",
            "USB Headphones",
            Some("1234:5678"),
            Some(HEADPHONES),
        ),
        // on USB, but it has no playback mode
        raw(
            5,
            "Mic",
            "A microphone",
            Some("1234:5678"),
            Some(
                "Capture:\n  Interface 1\n    Format: S16_LE\n    Channels: 1\n    Rates: 48000\n",
            ),
        ),
    ]);
    let cards = usb_cards(&source);
    assert_eq!(cards.len(), 2);
    assert_eq!(cards[0].usb_id, "17e9:6015");
    assert_eq!(cards[1].usb_id, "1234:5678");
    assert_eq!(cards[1].name, "USB Headphones");
    assert_eq!(cards[1].uuid(), "local-1234-5678");
    assert_eq!(cards[1].location(), "local:1234:5678");
    assert_eq!(cards[1].modes.len(), 8);
}

#[test]
fn the_number_and_the_id_may_change_and_the_device_is_still_the_same() {
    let before = Fixed(vec![raw(
        3,
        "USB",
        "USB Headphones",
        Some("1234:5678"),
        Some(HEADPHONES),
    )]);
    let after = Fixed(vec![raw(
        4,
        "USB_1",
        "USB Headphones",
        Some("1234:5678"),
        Some(HEADPHONES),
    )]);
    let (a, b) = (usb_cards(&before), usb_cards(&after));
    assert_eq!(a[0].uuid(), b[0].uuid());
    assert_ne!(a[0].number, b[0].number);
}

#[test]
fn two_cards_with_the_same_usb_id_get_different_uuids() {
    let source = Fixed(vec![
        raw(3, "USB", "Headphones", Some("1234:5678"), Some(HEADPHONES)),
        raw(
            4,
            "USB_1",
            "Headphones",
            Some("1234:5678"),
            Some(HEADPHONES),
        ),
    ]);
    let cards = usb_cards(&source);
    assert_eq!(cards[0].uuid(), "local-1234-5678");
    assert_eq!(cards[1].uuid(), "local-1234-5678-2");
}

#[cfg(target_os = "linux")]
mod proc {
    use super::*;
    use std::fs;

    #[test]
    fn a_copy_of_proc_asound_is_read_like_the_real_thing() {
        let root = std::env::temp_dir().join(format!("asound-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("card4")).unwrap();
        fs::create_dir_all(root.join("card0")).unwrap();
        fs::write(root.join("cards"), CARDS).unwrap();
        fs::write(root.join("card4/usbid"), "1234:5678\n").unwrap();
        fs::write(root.join("card4/usbbus"), "001/005\n").unwrap();
        fs::write(root.join("card4/stream0"), HEADPHONES).unwrap();
        let cards = usb_cards(&ProcAsound::at(&root));
        let _ = fs::remove_dir_all(&root);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].number, 4);
        assert_eq!(cards[0].uuid(), "local-1234-5678");
        assert_eq!(cards[0].modes.len(), 8);
    }

    #[test]
    fn a_computer_without_proc_asound_has_no_cards() {
        assert!(usb_cards(&ProcAsound::at("/nonexistent/asound")).is_empty());
    }
}

mod volume {
    use super::super::volume::{level_of, target_step};

    #[test]
    fn a_step_shows_a_level_and_the_ends_are_0_and_100() {
        assert_eq!(level_of(0, 16), 0);
        assert_eq!(level_of(15, 16), 100);
        assert_eq!(level_of(8, 16), 53);
    }

    #[test]
    fn a_request_goes_to_the_nearest_step() {
        assert_eq!(target_step(0, 8, 16), 0);
        assert_eq!(target_step(100, 8, 16), 15);
        assert_eq!(target_step(20, 8, 16), 3);
    }

    #[test]
    fn a_request_that_rounds_to_the_same_step_still_moves_one_step_the_way_it_asked() {
        // at step 8 the level is 53: 54 rounds to step 8 again, but it asked for more
        assert_eq!(target_step(54, 8, 16), 9);
        assert_eq!(target_step(52, 8, 16), 7);
        // the same level is no change at all
        assert_eq!(target_step(53, 8, 16), 8);
        // and the ends hold
        assert_eq!(target_step(100, 15, 16), 15);
        assert_eq!(target_step(0, 0, 16), 0);
    }
}

#[test]
fn the_real_headphones_are_found_by_their_usb_id_in_the_real_list_of_cards() {
    const REAL: &str = include_str!("../../tests/fixtures/asound/headphones_stream0.txt");
    const REAL_CARDS: &str = include_str!("../../tests/fixtures/asound/cards_real.txt");
    let cards = probe::parse_cards(REAL_CARDS);
    let (number, id, name) = cards.iter().find(|c| c.1 == "USB").unwrap().clone();
    let source = Fixed(vec![raw(number, &id, &name, Some("1234:5678"), Some(REAL))]);
    let found = usb_cards(&source);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "USB Headphones");
    assert_eq!(found[0].modes.len(), 8);
    assert!(found[0].modes.contains(&mode(96_000, 24)));
}

/// A card that is not plugged in is told so, and ALSA is not asked about it (it would print an
/// error to the terminal every time).
#[cfg(target_os = "linux")]
#[test]
fn a_card_that_is_gone_is_told_so_without_asking_alsa() {
    let gone = UsbCard {
        usb_id: "dead:beef".to_string(),
        number: 1,
        name: "Gone".to_string(),
        modes: vec![mode(44_100, 16)],
        instance: 0,
    };
    let io = alsa_card(&gone);
    let error = io.output.open(mode(44_100, 16)).err().unwrap();
    assert!(error.0.contains("not plugged in"), "{}", error.0);
    assert!(io.mixer.get().is_err());
    assert_eq!(io.mixer.steps(), 1);
}

/// Tests that need the headphones plugged in. They are run by hand:
/// `cargo test -p cacofone-streamer-core --lib hardware -- --ignored --nocapture`
#[cfg(target_os = "linux")]
mod hardware {
    use super::*;

    fn headphones() -> Option<UsbCard> {
        usb_cards(&ProcAsound::new())
            .into_iter()
            .find(|c| c.usb_id == "1234:5678")
    }

    fn hw_params(number: u32) -> String {
        std::fs::read_to_string(format!("/proc/asound/card{number}/pcm0p/sub0/hw_params"))
            .unwrap_or_default()
    }

    #[test]
    #[ignore = "needs the headphones"]
    fn every_declared_mode_opens_exactly_and_the_others_are_refused() {
        let card = headphones().expect("plug in the headphones");
        let io = alsa_card(&card);
        for m in &card.modes {
            let open = io.output.open(*m);
            let pcm = open.unwrap_or_else(|e| panic!("{} refused: {e}", m.resolution()));
            let params = hw_params(card.number);
            println!("--- {}: {}", m.resolution(), params.replace('\n', " | "));
            assert!(params.contains(&format!("rate: {} ", m.rate)), "{params}");
            drop(pcm);
        }
        for refused in [
            mode(44_100, 24),
            mode(88_200, 24),
            mode(192_000, 24),
            mode(192_000, 16),
            mode(88_200, 16),
        ] {
            match io.output.open(refused) {
                Ok(_) => panic!("{} was taken but is not declared", refused.resolution()),
                Err(e) => println!("--- {} refused: {e}", refused.resolution()),
            }
        }
    }

    #[test]
    #[ignore = "needs the headphones"]
    fn the_volume_control_has_the_steps_that_were_measured() {
        let card = headphones().expect("plug in the headphones");
        let io = alsa_card(&card);
        assert_eq!(io.mixer.steps(), 16);
        let now = io.mixer.get().unwrap();
        println!("--- volume step {now} of 16");
        io.mixer.set(now).unwrap();
    }
}

mod playing {
    use super::*;
    use crate::local::sink::{Played, parse_header, run};
    use std::sync::{Arc, Mutex};

    /// A WAV header that names this format.
    fn wav(format: OutputFormat) -> Vec<u8> {
        let mut header = vec![0u8; 44];
        header[0..4].copy_from_slice(b"RIFF");
        header[8..12].copy_from_slice(b"WAVE");
        header[24..28].copy_from_slice(&format.rate.to_le_bytes());
        header[34..36].copy_from_slice(&format.bits.to_le_bytes());
        header
    }

    /// A card that keeps what it is given, and that can be made to fail at the first write.
    #[derive(Default)]
    struct Card {
        opened: Mutex<Vec<OutputFormat>>,
        written: Arc<Mutex<Vec<u8>>>,
        fails: bool,
        cannot_open: bool,
    }

    struct Open(Arc<Mutex<Vec<u8>>>, bool);

    impl PcmOut for Open {
        fn write(&mut self, bytes: &[u8]) -> Result<(), SinkError> {
            if self.1 {
                return Err(SinkError("the card is gone".into()));
            }
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(())
        }
        fn drop_queued(&mut self) {}
        fn queued_frames(&mut self) -> u64 {
            0
        }
    }

    impl Output for Card {
        fn open(&self, mode: OutputFormat) -> Result<Box<dyn PcmOut>, SinkError> {
            if self.cannot_open {
                return Err(SinkError("the card is busy".into()));
            }
            self.opened.lock().unwrap().push(mode);
            Ok(Box::new(Open(Arc::clone(&self.written), self.fails)))
        }
    }

    async fn play(
        stream: Vec<u8>,
        card: Arc<Card>,
        modes: &[OutputFormat],
    ) -> Result<(), SinkError> {
        run(
            std::io::Cursor::new(stream),
            card,
            modes.into(),
            Arc::new(Played::default()),
            Arc::new(tokio::sync::Mutex::new(())),
        )
        .await
    }

    #[test]
    fn a_header_of_something_else_names_no_format() {
        assert_eq!(parse_header(b"RIFF"), None);
        let mut other = wav(mode(44_100, 16));
        other[8..12].copy_from_slice(b"AVI ");
        assert_eq!(parse_header(&other), None);
        assert_eq!(parse_header(&wav(mode(96_000, 24))), Some(mode(96_000, 24)));
    }

    #[tokio::test]
    async fn a_stream_that_is_not_wav_is_not_played() {
        let card = Arc::new(Card::default());
        let error = play(vec![0; 100], card.clone(), &[mode(44_100, 16)])
            .await
            .unwrap_err();
        assert!(error.0.contains("does not start as WAV"), "{error}");
        assert!(card.opened.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_card_without_a_mode_for_the_stream_says_so() {
        let card = Arc::new(Card::default());
        let error = play(wav(mode(96_000, 24)), card, &[mode(44_100, 16)])
            .await
            .unwrap_err();
        assert!(error.0.contains("no mode that carries"), "{error}");
    }

    #[tokio::test]
    async fn sixteen_bit_audio_is_widened_for_a_card_that_has_only_24_bit_at_the_rate() {
        let card = Arc::new(Card::default());
        let mut stream = wav(mode(44_100, 16));
        // two frames of stereo 16-bit
        stream.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        play(stream, card.clone(), &[mode(44_100, 24)])
            .await
            .unwrap();
        assert_eq!(*card.opened.lock().unwrap(), [mode(44_100, 24)]);
        assert_eq!(
            *card.written.lock().unwrap(),
            [0, 1, 2, 0, 3, 4, 0, 5, 6, 0, 7, 8]
        );
    }

    #[tokio::test]
    async fn a_card_that_cannot_be_opened_or_written_ends_the_stream_with_its_error() {
        let modes = [mode(44_100, 16)];
        let busy = Arc::new(Card {
            cannot_open: true,
            ..Card::default()
        });
        let error = play(wav(modes[0]), busy, &modes).await.unwrap_err();
        assert_eq!(error.0, "the card is busy");

        let failing = Arc::new(Card {
            fails: true,
            ..Card::default()
        });
        let mut stream = wav(modes[0]);
        stream.extend_from_slice(&[0; 400]);
        let error = play(stream, failing, &modes).await.unwrap_err();
        assert_eq!(error.0, "the card is gone");
    }

    struct Volume;

    impl Mixer for Volume {
        fn steps(&self) -> u32 {
            10
        }
        fn get(&self) -> Result<u32, SinkError> {
            Ok(3)
        }
        fn set(&self, _step: u32) -> Result<(), SinkError> {
            Ok(())
        }
    }

    #[test]
    fn a_card_is_shown_without_its_insides() {
        let card = super::Card {
            output: Arc::new(Card::default()),
            mixer: Arc::new(Volume),
        };
        assert_eq!(format!("{card:?}"), "Card");
    }
}
