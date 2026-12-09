//! Tests of the device description parser: realistic documents from the testkit presets,
//! hand-written edge cases, hostile documents and property tests.
#![allow(clippy::unwrap_used)] // an integration test fails by panicking

use proptest::prelude::*;
use streamer_core::ssdp::DeviceKind;
use streamer_core::upnp::{DescriptionError, ServiceKind, is_local_address, parse_description};
use streamer_testkit::presets::Preset;
use url::Url;

const AUTHORITY: &str = "192.0.2.20:49152";

fn location() -> Url {
    Url::parse(&format!("http://{AUTHORITY}/description.xml")).unwrap()
}

fn parse_preset(preset: Preset) -> streamer_core::upnp::DeviceDescription {
    let xml = preset.build("Living Room").xml(AUTHORITY);
    parse_description(xml.as_bytes(), &location()).unwrap()
}

/// A document with `body` as the content of the root device.
fn device_doc(body: &str) -> String {
    format!(
        "<?xml version=\"1.0\"?><root xmlns=\"urn:schemas-upnp-org:device-1-0\">\
         <specVersion><major>1</major><minor>0</minor></specVersion>\
         <device><UDN>uuid:11111111-2222-4333-8444-555555555555</UDN>{body}</device></root>"
    )
}

fn parse_text(xml: &str) -> Result<streamer_core::upnp::DeviceDescription, DescriptionError> {
    parse_description(xml.as_bytes(), &location())
}

#[test]
fn every_regular_preset_parses_and_matches_its_spec() {
    for preset in [
        Preset::RendererFlat,
        Preset::BoxWithEmbedded,
        Preset::ZoneplayerStyle,
        Preset::MediaServer,
        Preset::UrlbaseAbsolute,
        Preset::PrefixedNamespaces,
    ] {
        let spec = preset.build("Living Room");
        let description = parse_preset(preset);
        let uuids: Vec<&str> = description
            .nodes()
            .iter()
            .map(|n| n.uuid.as_str())
            .collect();
        assert_eq!(uuids, spec.uuids(), "{}", preset.name());
        let services: usize = description.nodes().iter().map(|n| n.services.len()).sum();
        assert_eq!(services, spec.services().len(), "{}", preset.name());
        assert_eq!(description.spec_version, Some((1, 0)), "{}", preset.name());
        for node in description.nodes() {
            assert!(!node.friendly_name.is_empty());
        }
    }
}

#[test]
fn a_flat_renderer_has_its_name_services_icons_and_absolute_urls() {
    let description = parse_preset(Preset::RendererFlat);
    let node = &description.root;
    assert_eq!(node.friendly_name, "Living Room");
    assert_eq!(node.kind, DeviceKind::MediaRenderer);
    assert!(node.dlna_docs.iter().any(|d| d.starts_with("DMR-")));
    assert_eq!(node.icons.len(), 4);
    let transport = node.service(ServiceKind::AVTransport).unwrap();
    assert_eq!(transport.version, 1);
    assert!(
        transport
            .control_url
            .starts_with(&format!("http://{AUTHORITY}/"))
    );
    assert!(transport.event_sub_url.is_some());
    assert!(node.service(ServiceKind::RenderingControl).is_some());
    assert!(node.service(ServiceKind::ContentDirectory).is_none());
    assert!(
        node.icons
            .iter()
            .all(|i| i.url.starts_with("http://192.0.2.20:49152/"))
    );
}

#[test]
fn a_box_is_a_tree_and_each_uuid_finds_its_own_node() {
    let spec = Preset::BoxWithEmbedded.build("Living Room");
    let description = parse_preset(Preset::BoxWithEmbedded);
    assert_eq!(description.root.devices.len(), spec.root.children.len());
    let server = spec
        .nodes()
        .into_iter()
        .find(|n| n.device_type.contains(":MediaServer:"))
        .unwrap();
    let renderer = spec
        .nodes()
        .into_iter()
        .find(|n| n.device_type.contains(":MediaRenderer:"))
        .unwrap();
    let server_node = description.find(&server.uuid).unwrap();
    let renderer_node = description.find(&renderer.uuid).unwrap();
    assert_eq!(server_node.kind, DeviceKind::MediaServer);
    assert_eq!(renderer_node.kind, DeviceKind::MediaRenderer);
    assert!(server_node.service(ServiceKind::ContentDirectory).is_some());
    assert!(renderer_node.service(ServiceKind::AVTransport).is_some());
    // services of an embedded device are not on the root, and not on each other
    assert!(description.root.service(ServiceKind::AVTransport).is_none());
    assert!(server_node.service(ServiceKind::AVTransport).is_none());
    assert!(
        renderer_node
            .service(ServiceKind::ContentDirectory)
            .is_none()
    );
    // lookups ignore case and surrounding whitespace, and unknown uuids find nothing
    assert!(
        description
            .find(&format!(" {} ", server.uuid.to_uppercase()))
            .is_some()
    );
    assert!(
        description
            .find("00000000-0000-0000-0000-000000000000")
            .is_none()
    );
}

#[test]
fn a_media_server_has_content_directory() {
    let description = parse_preset(Preset::MediaServer);
    assert_eq!(description.root.kind, DeviceKind::MediaServer);
    assert!(
        description
            .root
            .service(ServiceKind::ContentDirectory)
            .is_some()
    );
    assert!(
        description
            .root
            .service(ServiceKind::ConnectionManager)
            .is_some()
    );
}

#[test]
fn prefixed_namespaces_and_odd_capitalization_are_understood() {
    let description = parse_preset(Preset::PrefixedNamespaces);
    assert_eq!(description.root.friendly_name, "Living Room");
    assert!(description.root.service(ServiceKind::AVTransport).is_some());
}

#[test]
fn quirky_services_do_not_break_the_rest_of_the_device() {
    let spec = Preset::QuirkyServices.build("Living Room");
    let description = parse_preset(Preset::QuirkyServices);
    let services = &description.root.services;
    assert_eq!(services.len(), spec.services().len());
    assert!(
        services.iter().any(|s| s.event_sub_url.is_none()),
        "missing or empty event URL"
    );
    assert!(
        services.iter().any(|s| s.service_id.is_empty()),
        "missing serviceId"
    );
    // a URL on another port of the same host keeps its port
    assert!(services.iter().any(|s| !s.control_url.contains(":49152/")));
}

#[test]
fn no_name_uses_the_fallback_chain() {
    let description = parse_preset(Preset::NoName);
    assert!(!description.root.friendly_name.is_empty());
    let fallback = description
        .root
        .model_name
        .clone()
        .or(description.root.manufacturer.clone())
        .unwrap_or_else(|| "Unknown device".to_string());
    assert_eq!(description.root.friendly_name, fallback);
    let bare = parse_text(&device_doc("")).unwrap();
    assert_eq!(bare.root.friendly_name, "Unknown device");
    let model = parse_text(&device_doc(
        "<modelName>M1</modelName><manufacturer>Acme</manufacturer>",
    ))
    .unwrap();
    assert_eq!(model.root.friendly_name, "M1");
    let maker = parse_text(&device_doc("<manufacturer>Acme</manufacturer>")).unwrap();
    assert_eq!(maker.root.friendly_name, "Acme");
}

#[test]
fn urlbase_and_relative_urls() {
    let service = |url: &str| {
        format!(
            "<serviceList><service><serviceType>urn:schemas-upnp-org:service:AVTransport:2</serviceType>\
             <serviceId>urn:upnp-org:serviceId:AVTransport</serviceId><SCPDURL>{url}/scpd.xml</SCPDURL>\
             <controlURL>{url}/control</controlURL></service></serviceList>"
        )
    };
    // without URLBase: relative to the location, with and without a leading slash
    let a = parse_text(&device_doc(&service("/a"))).unwrap();
    assert_eq!(
        a.root.services[0].control_url,
        "http://192.0.2.20:49152/a/control"
    );
    assert_eq!(a.root.services[0].version, 2);
    let b = parse_text(&device_doc(&service("b"))).unwrap();
    assert_eq!(
        b.root.services[0].control_url,
        "http://192.0.2.20:49152/b/control"
    );
    // a valid URLBase on the same host wins over the location
    let xml = device_doc(&service("/a")).replace(
        "<device>",
        "<URLBase>http://192.0.2.20:8080/base/</URLBase><device>",
    );
    assert_eq!(
        parse_text(&xml).unwrap().root.services[0].control_url,
        "http://192.0.2.20:8080/a/control"
    );
    // an unusable URLBase is ignored
    let xml =
        device_doc(&service("/a")).replace("<device>", "<URLBase>not a url</URLBase><device>");
    assert_eq!(
        parse_text(&xml).unwrap().root.services[0].control_url,
        "http://192.0.2.20:49152/a/control"
    );
    // absolute URLs on the same host are kept as they are
    let abs = parse_text(&device_doc(&service("http://192.0.2.20:9000/x"))).unwrap();
    assert_eq!(
        abs.root.services[0].control_url,
        "http://192.0.2.20:9000/x/control"
    );
}

#[test]
fn services_with_broken_urls_are_dropped_and_the_rest_is_kept() {
    let body = "<serviceList>\
        <service><serviceType>urn:a:service:One:1</serviceType><SCPDURL>javascript:x</SCPDURL><controlURL>/c</controlURL></service>\
        <service><serviceType>urn:a:service:Two:1</serviceType><SCPDURL>/s</SCPDURL></service>\
        <service><serviceType></serviceType><SCPDURL>/s</SCPDURL><controlURL>/c</controlURL></service>\
        <service><serviceType>urn:a:service:Good:1</serviceType><SCPDURL>/s</SCPDURL><controlURL>/c</controlURL></service>\
        </serviceList>";
    let description = parse_text(&device_doc(body)).unwrap();
    let types: Vec<&str> = description
        .root
        .services
        .iter()
        .map(|s| s.service_type.as_str())
        .collect();
    assert_eq!(types, ["urn:a:service:Good:1"]);
    assert_eq!(description.root.services[0].kind, ServiceKind::Other);
}

#[test]
fn service_kinds_ignore_the_version_and_the_case_but_not_the_domain() {
    let kind = |s: &str| ServiceKind::from_service_type(s);
    assert_eq!(
        kind("urn:schemas-upnp-org:service:AVTransport:3"),
        (ServiceKind::AVTransport, 3)
    );
    assert_eq!(
        kind("URN:SCHEMAS-UPNP-ORG:SERVICE:contentdirectory:1"),
        (ServiceKind::ContentDirectory, 1)
    );
    assert_eq!(
        kind("urn:schemas-upnp-org:service:ConnectionManager:2").0,
        ServiceKind::ConnectionManager
    );
    assert_eq!(
        kind("urn:schemas-upnp-org:service:RenderingControl:1").0,
        ServiceKind::RenderingControl
    );
    assert_eq!(
        kind("urn:example-com:service:AVTransport:1").0,
        ServiceKind::Other
    );
    assert_eq!(
        kind("urn:schemas-upnp-org:service:AVTransport:x"),
        (ServiceKind::AVTransport, 1)
    );
    assert_eq!(kind(""), (ServiceKind::Other, 1));
}

#[test]
fn text_forms_cdata_entities_and_references() {
    let xml = device_doc(
        "<friendlyName><![CDATA[Kitchen & <Den>]]></friendlyName>\
         <manufacturer>Fish &amp; Chips &#65;&#x42;</manufacturer>",
    );
    let description = parse_text(&xml).unwrap();
    assert_eq!(description.root.friendly_name, "Kitchen & <Den>");
    assert_eq!(
        description.root.manufacturer.as_deref(),
        Some("Fish & Chips AB")
    );
}

#[test]
fn encodings_bom_utf8_latin1_and_invalid_bytes() {
    let mut with_bom = vec![0xEF, 0xBB, 0xBF];
    with_bom.extend_from_slice(device_doc("<friendlyName>Küche</friendlyName>").as_bytes());
    assert_eq!(
        parse_description(&with_bom, &location())
            .unwrap()
            .root
            .friendly_name,
        "Küche"
    );

    // ISO-8859-1: the byte 0xFC is "ü"
    assert!(String::from_utf8(vec![b'K', 0xFC]).is_err());
    let mut full = device_doc("<friendlyName>K").into_bytes();
    full.truncate(full.len() - "</device></root>".len());
    full.push(0xFC);
    full.extend_from_slice(b"che</friendlyName></device></root>");
    assert_eq!(
        parse_description(&full, &location())
            .unwrap()
            .root
            .friendly_name,
        "Küche"
    );

    // arbitrary invalid bytes inside a text node do not break anything
    let mut junk = device_doc("<friendlyName>").into_bytes();
    junk.truncate(junk.len() - "</device></root>".len());
    junk.extend_from_slice(&[0xFF, 0xFE, 0x80, b'x']);
    junk.extend_from_slice(b"</friendlyName></device></root>");
    assert!(parse_description(&junk, &location()).is_ok());
}

#[test]
fn duplicates_first_wins_and_whitespace_is_trimmed() {
    let description = parse_text(&device_doc(
        "<friendlyName>  First \n</friendlyName><friendlyName>Second</friendlyName>",
    ))
    .unwrap();
    assert_eq!(description.root.friendly_name, "First");
}

#[test]
fn serial_numbers_and_upc_never_appear_in_the_result() {
    // the testkit always emits synthetic ones, so this checks the real path
    let spec = Preset::RendererFlat.build("Living Room");
    let xml = spec.xml(AUTHORITY);
    assert!(xml.contains("serialNumber") && xml.contains("UPC"));
    let description = parse_description(xml.as_bytes(), &location()).unwrap();
    let json = serde_json::to_string(&description).unwrap();
    assert!(!json.to_ascii_lowercase().contains("serial"));
    assert!(!json.contains("upc"));
    let serial = xml
        .split("<serialNumber>")
        .nth(1)
        .and_then(|rest| rest.split("</serialNumber>").next())
        .unwrap();
    assert!(!serial.is_empty());
    assert!(!json.contains(serial), "the serial number leaked");
    let xml = device_doc("<serialNumber>SN-9999-LEAK</serialNumber><UPC>123456789012</UPC>");
    let json = serde_json::to_string(&parse_text(&xml).unwrap()).unwrap();
    assert!(!json.contains("LEAK") && !json.contains("123456789012"));
}

#[test]
fn icons_numbers_and_limits() {
    let icon = |mime: &str, w: &str, url: &str| {
        format!(
            "<icon><mimetype>{mime}</mimetype><width>{w}</width><height>x</height><depth>24</depth><url>{url}</url></icon>"
        )
    };
    let body = format!(
        "<iconList>{}{}{}</iconList>",
        icon("image/png", "48", "/a.png"),
        icon("", "48", "/no-mime.png"),
        icon("image/jpeg", "-5", "/b.jpg"),
    );
    let node = parse_text(&device_doc(&body)).unwrap().root;
    assert_eq!(node.icons.len(), 2);
    assert_eq!(
        (
            node.icons[0].width,
            node.icons[0].height,
            node.icons[0].depth
        ),
        (Some(48), None, Some(24))
    );
    assert_eq!(
        node.icons[1].width, None,
        "a negative width is not a number"
    );

    let many: String = (0..40)
        .map(|i| icon("image/png", "48", &format!("/{i}.png")))
        .collect();
    let node = parse_text(&device_doc(&format!("<iconList>{many}</iconList>")))
        .unwrap()
        .root;
    assert_eq!(node.icons.len(), 16);
    assert!(node.icons[15].url.ends_with("/15.png"));

    let many: String = (0..100)
        .map(|i| format!("<service><serviceType>urn:a:service:S{i}:1</serviceType><SCPDURL>/s</SCPDURL><controlURL>/c</controlURL></service>"))
        .collect();
    let node = parse_text(&device_doc(&format!("<serviceList>{many}</serviceList>")))
        .unwrap()
        .root;
    assert_eq!(node.services.len(), 64);

    let docs: String = (0..20).map(|i| format!("<dlna:X_DLNADOC xmlns:dlna=\"urn:schemas-dlna-org:device-1-0\">DMR-{i}</dlna:X_DLNADOC>")).collect();
    let node = parse_text(&device_doc(&docs)).unwrap().root;
    assert_eq!(node.dlna_docs.len(), 8);
}

#[test]
fn control_characters_are_removed_and_long_strings_truncated_on_character_boundaries() {
    let long = "é".repeat(400);
    let xml = device_doc(&format!(
        "<friendlyName>Li\u{007F}vi\u{0085}ng\u{009B}[31m Room</friendlyName><modelName>{long}</modelName>"
    ));
    let node = parse_text(&xml).unwrap_or_else(|e| panic!("{e}")).root;
    assert!(!node.friendly_name.chars().any(char::is_control));
    assert_eq!(node.model_name.as_deref().unwrap().chars().count(), 256);
    // an over-long name made of 4-byte characters is cut on a boundary, not in the middle
    let emoji = "🎵".repeat(300);
    let node = parse_text(&device_doc(&format!(
        "<friendlyName>{emoji}</friendlyName>"
    )))
    .unwrap()
    .root;
    assert_eq!(node.friendly_name.chars().count(), 256);
}

#[test]
fn the_udn_is_cleaned_and_validated() {
    let with = |udn: &str| {
        format!("<?xml version=\"1.0\"?><root><device><UDN>{udn}</UDN></device></root>")
    };
    assert_eq!(
        parse_text(&with("uuid:abc-123")).unwrap().root.uuid,
        "abc-123"
    );
    assert_eq!(
        parse_text(&with("  UUID: abc-123 ")).unwrap().root.uuid,
        "abc-123"
    );
    assert_eq!(parse_text(&with("abc-123")).unwrap().root.uuid, "abc-123");
    for bad in ["", "uuid:", "   ", &"x".repeat(101)] {
        assert_eq!(
            parse_text(&with(bad)).unwrap_err(),
            DescriptionError::MissingUdn,
            "{bad:?}"
        );
    }
    let none = "<root><device><friendlyName>x</friendlyName></device></root>";
    assert_eq!(parse_text(none).unwrap_err(), DescriptionError::MissingUdn);
}

#[test]
fn an_embedded_device_without_a_valid_udn_is_skipped() {
    let body = "<deviceList>\
        <device><deviceType>urn:schemas-upnp-org:device:MediaServer:1</deviceType></device>\
        <device><UDN>uuid:good</UDN><deviceType>urn:schemas-upnp-org:device:MediaServer:1</deviceType></device>\
        </deviceList>";
    let description = parse_text(&device_doc(body)).unwrap();
    assert_eq!(description.root.devices.len(), 1);
    assert_eq!(description.root.devices[0].uuid, "good");
}

#[test]
fn not_a_description() {
    assert!(matches!(
        parse_text(""),
        Err(DescriptionError::InvalidXml(_))
    ));
    assert!(matches!(
        parse_text("hello"),
        Err(DescriptionError::InvalidXml(_))
    ));
    assert!(matches!(
        parse_text("<root><device><UDN>uuid:x"),
        Err(DescriptionError::InvalidXml(_))
    ));
    assert!(matches!(
        parse_text("<a><b></a></b>"),
        Err(DescriptionError::InvalidXml(_))
    ));
    assert!(matches!(
        parse_text("<html><body/></html>"),
        Err(DescriptionError::InvalidXml(_))
    ));
    assert_eq!(
        parse_text("<root/>").unwrap_err(),
        DescriptionError::MissingDevice
    );
    assert_eq!(
        parse_text("<root><specVersion/></root>").unwrap_err(),
        DescriptionError::MissingDevice
    );
}

#[test]
fn error_messages_never_contain_document_text() {
    let secret = "TOP-SECRET-TEXT";
    let docs = [
        format!("<{secret}><b></{secret}>"),
        format!("<{secret}/>"),
        format!("<root><{secret}></root>"),
    ];
    for doc in docs {
        let error = parse_text(&doc).unwrap_err().to_string();
        assert!(!error.contains(secret), "{error}");
    }
}

#[test]
fn hostile_documents_are_refused_quickly() {
    let started = std::time::Instant::now();
    let check = |preset: Preset, expected: fn(&DescriptionError) -> bool| {
        let xml = preset.build("x").xml(AUTHORITY);
        let error = parse_description(xml.as_bytes(), &location()).unwrap_err();
        assert!(expected(&error), "{}: {error:?}", preset.name());
    };
    check(Preset::HostileDtd, |e| {
        matches!(e, DescriptionError::InvalidXml(_))
    });
    check(Preset::HostileMany, |e| {
        matches!(e, DescriptionError::TooComplex)
    });
    check(Preset::HostileDeep, |e| {
        matches!(e, DescriptionError::TooComplex)
    });
    check(Preset::HostileHuge, |e| {
        matches!(e, DescriptionError::TooLarge)
    });
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    // five megabytes of anything
    assert_eq!(
        parse_description(&vec![b'a'; 5 * 1024 * 1024], &location()).unwrap_err(),
        DescriptionError::TooLarge
    );
}

#[test]
fn deep_documents_do_not_overflow_a_small_stack() {
    let handle = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(|| {
            let deep = format!("<root>{}{}</root>", "<a>".repeat(900), "</a>".repeat(900));
            assert_eq!(parse_text(&deep).unwrap_err(), DescriptionError::TooComplex);
            let beyond = format!("<root>{}{}</root>", "<a>".repeat(5000), "</a>".repeat(5000));
            assert!(parse_text(&beyond).is_err());
            // the same through the device tree
            let nested = |levels: usize| {
                let mut body = String::new();
                for i in 0..levels {
                    body.push_str(&format!("<deviceList><device><UDN>uuid:n{i}</UDN>"));
                }
                for _ in 0..levels {
                    body.push_str("</device></deviceList>");
                }
                device_doc(&body)
            };
            assert!(
                parse_text(&nested(4)).is_ok(),
                "five levels of devices are allowed"
            );
            assert_eq!(
                parse_text(&nested(5)).unwrap_err(),
                DescriptionError::TooComplex
            );
        })
        .unwrap();
    handle.join().unwrap();
}

#[test]
fn too_many_devices_are_refused() {
    let embedded = |count: usize| {
        let list: String = (0..count)
            .map(|i| format!("<device><UDN>uuid:e{i}</UDN></device>"))
            .collect();
        device_doc(&format!("<deviceList>{list}</deviceList>"))
    };
    assert!(
        parse_text(&embedded(31)).is_ok(),
        "root and 31 embedded make 32"
    );
    assert_eq!(
        parse_text(&embedded(32)).unwrap_err(),
        DescriptionError::TooComplex
    );
}

#[test]
fn entities_are_never_expanded() {
    let xml = "<?xml version=\"1.0\"?><!DOCTYPE root [<!ENTITY e \"EXPANDED\">]>\
               <root><device><UDN>uuid:x</UDN><friendlyName>&e;</friendlyName></device></root>";
    assert!(matches!(
        parse_text(xml),
        Err(DescriptionError::InvalidXml(_))
    ));
}

fn all_urls(description: &streamer_core::upnp::DeviceDescription) -> Vec<String> {
    let mut urls = Vec::new();
    for node in description.nodes() {
        urls.extend(node.presentation_url.clone());
        urls.extend(node.icons.iter().map(|i| i.url.clone()));
        for service in &node.services {
            urls.push(service.scpd_url.clone());
            urls.push(service.control_url.clone());
            urls.extend(service.event_sub_url.clone());
        }
    }
    urls
}

#[test]
fn a_urlbase_on_another_host_is_ignored() {
    let spec = Preset::UrlbaseForeign.build("Living Room");
    let xml = spec.xml(AUTHORITY);
    assert!(
        xml.contains("<URLBase>") || xml.contains("URLBase"),
        "the preset must have one"
    );
    let description = parse_description(xml.as_bytes(), &location()).unwrap();
    let urls = all_urls(&description);
    assert!(!urls.is_empty());
    assert!(
        urls.iter()
            .all(|u| u.starts_with("http://192.0.2.20:49152/")),
        "{urls:?}"
    );
    assert_eq!(description.root.services.len(), spec.services().len());
}

#[test]
fn urls_on_other_hosts_are_dropped_but_the_device_is_kept() {
    let description = parse_preset(Preset::ForeignUrls);
    assert!(!description.root.friendly_name.is_empty());
    assert!(description.root.presentation_url.is_none());
    for url in all_urls(&description) {
        assert!(url.starts_with("http://192.0.2.20:"), "{url}");
    }
    let spec = Preset::ForeignUrls.build("Living Room");
    let kept: usize = description.nodes().iter().map(|n| n.services.len()).sum();
    assert!(
        kept < spec.services().len(),
        "services with foreign control or SCPD URLs are dropped"
    );
}

#[test]
fn hand_written_foreign_and_malicious_urls_never_get_through() {
    let service = |scpd: &str, control: &str, event: &str| {
        format!(
            "<serviceList><service><serviceType>urn:a:service:S:1</serviceType>\
             <SCPDURL>{scpd}</SCPDURL><controlURL>{control}</controlURL>\
             <eventSubURL>{event}</eventSubURL></service></serviceList>"
        )
    };
    let bad = [
        "http://192.0.2.99/x",
        "//192.0.2.99/x",
        "http://127.0.0.1:8080/admin",
        "http://localhost/x",
        "http://u:p@192.0.2.20/x",
        "https://192.0.2.20/x",
        "javascript:x",
        "file:///etc/passwd",
    ];
    for url in bad {
        let escaped = url.replace('&', "&amp;");
        let doc = parse_text(&device_doc(&service("/s", &escaped, "/e"))).unwrap();
        assert!(doc.root.services.is_empty(), "control {url}");
        let doc = parse_text(&device_doc(&service(&escaped, "/c", "/e"))).unwrap();
        assert!(doc.root.services.is_empty(), "scpd {url}");
        // a bad event URL costs only the event URL
        let doc = parse_text(&device_doc(&service("/s", "/c", &escaped))).unwrap();
        assert_eq!(doc.root.services.len(), 1, "event {url}");
        assert_eq!(doc.root.services[0].event_sub_url, None, "event {url}");
        let doc = parse_text(&device_doc(&format!(
            "<presentationURL>{escaped}</presentationURL>"
        )))
        .unwrap();
        assert_eq!(doc.root.presentation_url, None, "presentation {url}");
        let doc = parse_text(&device_doc(&format!(
            "<iconList><icon><mimetype>image/png</mimetype><url>{escaped}</url></icon></iconList>"
        )))
        .unwrap();
        assert!(doc.root.icons.is_empty(), "icon {url}");
    }
    // a URLBase on another host or with credentials changes nothing
    for base in [
        "http://192.0.2.99/",
        "http://0.0.0.0:49152/",
        "http://u:p@192.0.2.20/",
        "http://localhost/",
    ] {
        let xml = device_doc(&service("/s", "/c", "/e"))
            .replace("<device>", &format!("<URLBase>{base}</URLBase><device>"));
        let doc = parse_text(&xml).unwrap();
        assert_eq!(
            doc.root.services[0].control_url, "http://192.0.2.20:49152/c",
            "{base}"
        );
    }
    // the same host is fine, with a different port too
    let doc = parse_text(&device_doc(&service("/s", "http://192.0.2.20:9/c", "/e"))).unwrap();
    assert_eq!(doc.root.services[0].control_url, "http://192.0.2.20:9/c");
}

#[test]
fn embedded_devices_obey_the_same_policy() {
    let body = "<deviceList><device><UDN>uuid:inner</UDN><serviceList><service>\
        <serviceType>urn:a:service:S:1</serviceType><SCPDURL>http://192.0.2.99/s</SCPDURL>\
        <controlURL>/c</controlURL></service></serviceList></device></deviceList>";
    let doc = parse_text(&device_doc(body)).unwrap();
    assert!(doc.root.devices[0].services.is_empty());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn random_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..2000)) {
        let _ = parse_description(&bytes, &location());
    }

    #[test]
    fn mutations_of_a_valid_document_never_panic(
        edits in proptest::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..20),
        cut in proptest::option::of(any::<prop::sample::Index>()),
    ) {
        let mut bytes = Preset::BoxWithEmbedded.build("Living Room").xml(AUTHORITY).into_bytes();
        for (index, byte) in edits {
            let at = index.index(bytes.len());
            bytes[at] = byte;
        }
        if let Some(cut) = cut {
            bytes.truncate(cut.index(bytes.len()));
        }
        if let Ok(description) = parse_description(&bytes, &location()) {
            // whatever survives is clean
            for node in description.nodes() {
                prop_assert!(!node.friendly_name.is_empty());
                prop_assert!(!node.uuid.is_empty());
                prop_assert!(!node.friendly_name.chars().any(char::is_control));
            }
        }
    }
}

proptest! {
    #[test]
    fn is_local_address_agrees_with_a_reference(a in any::<u8>(), b in any::<u8>(), c in any::<u8>(), d in any::<u8>()) {
        let expected = a == 10
            || a == 127
            || (a == 172 && (16..=31).contains(&b))
            || (a == 192 && b == 168)
            || (a == 169 && b == 254)
            || (a == 100 && (64..=127).contains(&b));
        prop_assert_eq!(is_local_address(std::net::Ipv4Addr::new(a, b, c, d)), expected);
    }

    #[test]
    fn no_url_in_a_result_leaves_the_location_host(value in "[ -~]{0,60}") {
        let doc = format!(
            "<serviceList><service><serviceType>urn:a:service:S:1</serviceType>\
             <SCPDURL>x</SCPDURL><controlURL>y</controlURL><eventSubURL>{}</eventSubURL></service></serviceList>\
             <presentationURL>{}</presentationURL>",
            value.replace(['&', '<'], ""),
            value.replace(['&', '<'], "")
        );
        if let Ok(description) = parse_text(&device_doc(&doc)) {
            for url in all_urls(&description) {
                let parsed = Url::parse(&url).unwrap();
                prop_assert_eq!(parsed.host_str(), Some("192.0.2.20"));
                prop_assert_eq!(parsed.scheme(), "http");
                prop_assert!(parsed.username().is_empty() && parsed.password().is_none());
            }
        }
    }
}
