use super::didl::didl_date;
use super::*;
use roxmltree::Document;

#[test]
fn escapes_markup() {
    assert_eq!(escape("a<b>&\"'"), "a&lt;b&gt;&amp;&quot;&apos;");
}

#[test]
fn titles_cannot_break_out_of_the_metadata() {
    let didl = didl_for_radio("http://x/y?a=1&b=2", "</dc:title><evil/>", None);
    assert!(Document::parse(&didl).is_ok());
    assert!(!didl.contains("<evil/>"));
}

#[test]
fn the_envelope_is_well_formed() {
    let xml = soap_envelope(
        "urn:schemas-upnp-org:service:AVTransport:1",
        "Play",
        "<InstanceID>0</InstanceID>",
    );
    assert!(Document::parse(&xml).is_ok());
}

#[test]
fn reads_the_status() {
    let info = br#"<s:Envelope xmlns:s="x"><s:Body><u:GetTransportInfoResponse xmlns:u="y"><CurrentTransportState>PLAYING</CurrentTransportState></u:GetTransportInfoResponse></s:Body></s:Envelope>"#;
    let didl = escape(&didl_for_radio("http://x/s", "Jazz & Soul", None));
    let position = format!(
        r#"<s:Envelope xmlns:s="x"><s:Body><u:GetPositionInfoResponse xmlns:u="y"><TrackURI>http://x/s</TrackURI><TrackMetaData>{didl}</TrackMetaData></u:GetPositionInfoResponse></s:Body></s:Envelope>"#
    );
    let status = parse_status(info, position.as_bytes());
    assert_eq!(status.state, TransportState::Playing);
    assert_eq!(status.uri.as_deref(), Some("http://x/s"));
    assert_eq!(status.title.as_deref(), Some("Jazz & Soul"));
}

#[test]
fn the_supported_types_are_read_from_the_sink() {
    let sink = "http-get:*:audio/mpeg:*,http-get:*:audio/L16;rate=44100;channels=2:*,\
http-get:*:audio/FLAC:*,http-get:*:audio/flac:*,junk";
    assert_eq!(
        parse_sink(sink),
        ["audio/mpeg", "audio/l16", "audio/flac"],
        "lowercase, without parameters, each once"
    );
    assert!(parse_sink("").is_empty());
}

#[test]
fn the_stream_type_goes_into_the_metadata() {
    let typed = didl_for_radio_typed("http://x/s", "T", None, Some("audio/flac"));
    assert!(typed.contains("protocolInfo=\"http-get:*:audio/flac:*\""));
    assert!(didl_for_radio("http://x/s", "T", None).contains("http-get:*:*:*"));
    // a hostile type cannot break out of the attribute
    let evil = didl_for_radio_typed("http://x/s", "T", None, Some("\"><x/>"));
    assert!(Document::parse(&evil).is_ok());
}

fn song() -> TrackInfo {
    TrackInfo {
        artist: Some("Thompson Twins".to_string()),
        title: Some("Hold Me Now".to_string()),
        album: Some("Greatest Hits".to_string()),
        date: Some("1996".to_string()),
        genre: Some("Pop Rock".to_string()),
    }
}

fn element<'a>(doc: &'a Document, name: &str) -> Option<&'a str> {
    doc.descendants()
        .find(|n| n.is_element() && n.tag_name().name() == name)
        .and_then(|n| n.text())
}

#[test]
fn the_format_of_the_audio_is_told_in_the_res_when_it_is_known() {
    let meta = StreamMeta {
        station: "Example Radio",
        logo: None,
        mime: Some("audio/wav"),
        track: None,
        audio: Some(AudioInfo {
            sample_rate: 192_000,
            bits: 24,
            channels: 2,
        }),
    };
    let didl = didl_for_stream("http://x/stream.wav", &meta);
    let doc = Document::parse(&didl).expect("well formed");
    let res = doc
        .descendants()
        .find(|n| n.has_tag_name("res"))
        .expect("a res");
    assert_eq!(res.attribute("sampleFrequency"), Some("192000"));
    assert_eq!(res.attribute("bitsPerSample"), Some("24"));
    assert_eq!(res.attribute("nrAudioChannels"), Some("2"));
    // bytes per second: 192000 * 3 * 2
    assert_eq!(res.attribute("bitrate"), Some("1152000"));
    assert_eq!(
        res.attribute("protocolInfo"),
        Some(
            &format!(
                "http-get:*:audio/wav:{}",
                crate::stream::wavrelay::LIVE_FEATURES
            )[..]
        )
    );
    // without it, the res has only the protocol
    let plain = didl_for_stream(
        "http://x/stream.wav",
        &StreamMeta {
            audio: None,
            ..meta
        },
    );
    assert!(!plain.contains("sampleFrequency"));
    assert!(!plain.contains("audioFormat"));
    // the entry that some renderers show the format from
    assert!(didl.contains(r#"<desc id="audioFormat""#));
    assert!(didl.contains(">PCM</desc>"));
}

#[test]
fn the_song_is_told_to_the_renderer_with_the_station() {
    let track = song();
    let meta = StreamMeta {
        station: "Example Radio",
        logo: Some("http://example.org/logo.png"),
        mime: Some("audio/flac"),
        track: Some(&track),
        audio: None,
    };
    let didl = didl_for_stream("http://x/s.flac", &meta);
    let doc = Document::parse(&didl).expect("well formed");
    assert_eq!(element(&doc, "title"), Some("Hold Me Now"));
    assert_eq!(element(&doc, "artist"), Some("Thompson Twins"));
    assert_eq!(element(&doc, "creator"), Some("Thompson Twins"));
    assert_eq!(element(&doc, "album"), Some("Greatest Hits"));
    assert_eq!(
        element(&doc, "date"),
        Some("1996-01-01"),
        "DIDL-Lite wants a full date"
    );
    assert_eq!(element(&doc, "genre"), Some("Pop Rock"));
    assert_eq!(
        element(&doc, "albumArtURI"),
        Some("http://example.org/logo.png")
    );
    assert!(didl.contains("http-get:*:audio/flac:*"));
}

#[test]
fn without_a_song_the_station_is_what_is_told() {
    let meta = StreamMeta {
        station: "Example Radio",
        ..StreamMeta::default()
    };
    let didl = didl_for_stream("http://x/s", &meta);
    let doc = Document::parse(&didl).unwrap();
    assert_eq!(element(&doc, "title"), Some("Example Radio"));
    assert_eq!(element(&doc, "artist"), None);
    assert_eq!(element(&doc, "album"), None);
    // an empty song is no song
    let empty = TrackInfo::default();
    let meta = StreamMeta {
        station: "Example Radio",
        track: Some(&empty),
        ..StreamMeta::default()
    };
    assert_eq!(didl_for_stream("http://x/s", &meta), didl);
}

#[test]
fn what_the_station_does_not_say_is_filled_in_from_the_station() {
    // a station that puts it all in the title: no artist, no album
    let track = TrackInfo {
        title: Some("Three Days Grace - Break".to_string()),
        ..TrackInfo::default()
    };
    let meta = StreamMeta {
        station: "BDPST Rock",
        track: Some(&track),
        ..StreamMeta::default()
    };
    let doc_text = didl_for_stream("http://x/s", &meta);
    let doc = Document::parse(&doc_text).unwrap();
    assert_eq!(element(&doc, "title"), Some("Three Days Grace - Break"));
    assert_eq!(element(&doc, "artist"), None);
    assert_eq!(
        element(&doc, "album"),
        Some("BDPST Rock"),
        "so the station still shows"
    );
    assert_eq!(element(&doc, "date"), None);
}

#[test]
fn a_song_cannot_break_out_of_the_metadata() {
    let track = TrackInfo {
        artist: Some("</upnp:artist><evil/>".to_string()),
        title: Some("a & b <c>".to_string()),
        album: Some("\"quoted\"".to_string()),
        ..TrackInfo::default()
    };
    let meta = StreamMeta {
        station: "S",
        track: Some(&track),
        ..StreamMeta::default()
    };
    let didl = didl_for_stream("http://x/s?a=1&b=2", &meta);
    let doc = Document::parse(&didl).expect("still well formed");
    assert!(!didl.contains("<evil/>"));
    assert_eq!(element(&doc, "title"), Some("a & b <c>"));
}

#[test]
fn dates_are_made_into_dates_and_other_text_is_left_out() {
    assert_eq!(didl_date("1996").as_deref(), Some("1996-01-01"));
    assert_eq!(didl_date("2021-05-17").as_deref(), Some("2021-05-17"));
    assert_eq!(didl_date(" 1996 ").as_deref(), Some("1996-01-01"));
    for bad in ["", "96", "02/2022", "1996-5-1", "last year", "19960"] {
        assert_eq!(didl_date(bad), None, "{bad:?}");
    }
}

#[test]
fn the_artist_and_album_that_a_renderer_reports_are_read() {
    let info = br#"<s:Envelope xmlns:s="x"><s:Body><u:R xmlns:u="y"><CurrentTransportState>PLAYING</CurrentTransportState></u:R></s:Body></s:Envelope>"#;
    let track = song();
    let meta = StreamMeta {
        station: "Example Radio",
        track: Some(&track),
        ..StreamMeta::default()
    };
    let didl = escape(&didl_for_stream("http://x/s", &meta));
    let position = format!(
        r#"<s:Envelope xmlns:s="x"><s:Body><u:R xmlns:u="y"><TrackURI>http://x/s</TrackURI><TrackMetaData>{didl}</TrackMetaData></u:R></s:Body></s:Envelope>"#
    );
    let status = parse_status(info, position.as_bytes());
    assert_eq!(status.title.as_deref(), Some("Hold Me Now"));
    assert_eq!(status.artist.as_deref(), Some("Thompson Twins"));
    assert_eq!(status.album.as_deref(), Some("Greatest Hits"));
    // a renderer that says nothing about them
    let status = parse_status(info, b"");
    assert_eq!((status.artist, status.album), (None, None));
}

#[test]
fn formats_seek_times() {
    assert_eq!(format_time(0), "0:00:00");
    assert_eq!(format_time(75), "0:01:15");
    assert_eq!(format_time(3725), "1:02:05");
}

#[test]
fn placeholder_times_are_not_times() {
    assert!(is_time("0:03:21"));
    assert!(!is_time("0:00:00"));
    assert!(!is_time("NOT_IMPLEMENTED"));
}

#[test]
fn volume_changes_stay_in_range() {
    assert_eq!(VolumeChange::Step(5).apply(98), 100);
    assert_eq!(VolumeChange::Step(-5).apply(3), 0);
    assert_eq!(VolumeChange::Set(30).apply(80), 30);
    assert_eq!(VolumeChange::Set(130).apply(80), 100);
}

#[test]
fn a_missing_answer_gives_unknown() {
    let status = parse_status(b"", b"");
    assert_eq!(status.state, TransportState::Unknown);
    assert_eq!((status.uri, status.title), (None, None));
}

#[test]
fn reads_a_fault() {
    let body = br#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><s:Fault><detail>
<UPnPError xmlns="urn:schemas-upnp-org:control-1-0"><errorCode>714</errorCode><errorDescription>Illegal MIME-type</errorDescription></UPnPError>
</detail></s:Fault></s:Body></s:Envelope>"#;
    assert_eq!(
        parse_fault(body),
        Some((714, "Illegal MIME-type".to_string()))
    );
    assert_eq!(parse_fault(b"not xml"), None);
}
