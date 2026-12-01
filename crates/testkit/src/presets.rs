//! Ready-made fake devices.
//!
//! The shapes are modeled on common product shapes and on public documentation. They are
//! **not** copies of any real device: names, uuids and vendors are made up.

use std::fmt::Write;

use crate::xml::{
    DescriptionBuilder, DeviceBuilder, DeviceSpec, ElementCase, EventUrl, NamespaceStyle,
    PathStyle, ServiceDef, ServiceUrls, UrlBase, uuid_from_seed,
};

const RENDERER: &str = "urn:schemas-upnp-org:device:MediaRenderer:1";
const SERVER: &str = "urn:schemas-upnp-org:device:MediaServer:1";
const AV_TRANSPORT: &str = "urn:schemas-upnp-org:service:AVTransport:1";
const RENDERING_CONTROL: &str = "urn:schemas-upnp-org:service:RenderingControl:1";
const CONNECTION_MANAGER: &str = "urn:schemas-upnp-org:service:ConnectionManager:1";
const CONTENT_DIRECTORY: &str = "urn:schemas-upnp-org:service:ContentDirectory:1";
const PLAY_QUEUE: &str = "urn:schemas-example-com:service:PlayQueue:1";
const QPLAY: &str = "urn:schemas-tencent-com:service:QPlay:1";
const MANUFACTURER: &str = "Example Audio";
const MODEL_DESCRIPTION: &str = "Cacofone test device (simulator)";

/// A ready-made device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Preset {
    /// A single network speaker: one `MediaRenderer` with the standard services, a vendor
    /// queue service and a QPlay-style service, DLNA document `DMR-1.50`, four icons.
    /// HTTP: keep-alive, `Last-Modified` in 1970, `SERVER: Linux`.
    RendererFlat,
    /// A multi-room amplifier: a root device of a vendor type with four embedded devices
    /// (renderer, zone services, media server, vendor device). SSDP announces the embedded
    /// uuids for server and renderer. No `URLBase`, `Connection: close`.
    BoxWithEmbedded,
    /// A zone-player style speaker: a `ZonePlayer` root with an embedded media server and
    /// renderer, topology and properties services, `/xml/device_description.xml`.
    /// Modeled on public documentation only, never checked against a real speaker.
    ZoneplayerStyle,
    /// A plain media server with `ContentDirectory` and a media receiver registrar.
    MediaServer,
    /// Like [`RendererFlat`](Preset::RendererFlat), but `URLBase` points at another host.
    UrlbaseForeign,
    /// Like [`RendererFlat`](Preset::RendererFlat), with an absolute `URLBase` on its own host.
    UrlbaseAbsolute,
    /// Like [`RendererFlat`](Preset::RendererFlat), with namespace prefixes and odd capitalization.
    PrefixedNamespaces,
    /// Service, icon and presentation URLs that point at other hosts (all must be rejected).
    ForeignUrls,
    /// No `friendlyName`: exercises the fallback chain.
    NoName,
    /// Service quirks: a missing and an empty `eventSubURL`, absolute URLs on another port of
    /// the same host, a missing `serviceId`, and odd capitalization.
    QuirkyServices,
    /// A description larger than any sensible limit (about 2 MiB).
    HostileHuge,
    /// Elements nested 200 levels deep.
    HostileDeep,
    /// 150000 elements.
    HostileMany,
    /// A DTD with nested entities ("billion laughs"); expanded it would take gigabytes.
    HostileDtd,
}

impl Preset {
    /// Every preset.
    pub const ALL: [Preset; 14] = [
        Preset::RendererFlat,
        Preset::BoxWithEmbedded,
        Preset::ZoneplayerStyle,
        Preset::MediaServer,
        Preset::UrlbaseForeign,
        Preset::UrlbaseAbsolute,
        Preset::PrefixedNamespaces,
        Preset::ForeignUrls,
        Preset::NoName,
        Preset::QuirkyServices,
        Preset::HostileHuge,
        Preset::HostileDeep,
        Preset::HostileMany,
        Preset::HostileDtd,
    ];

    /// The stable kebab-case name (used by the simulator's `--preset`).
    pub fn name(self) -> &'static str {
        match self {
            Preset::RendererFlat => "renderer-flat",
            Preset::BoxWithEmbedded => "box-with-embedded",
            Preset::ZoneplayerStyle => "zoneplayer-style",
            Preset::MediaServer => "media-server",
            Preset::UrlbaseForeign => "urlbase-foreign",
            Preset::UrlbaseAbsolute => "urlbase-absolute",
            Preset::PrefixedNamespaces => "prefixed-namespaces",
            Preset::ForeignUrls => "foreign-urls",
            Preset::NoName => "no-name",
            Preset::QuirkyServices => "quirky-services",
            Preset::HostileHuge => "hostile-huge",
            Preset::HostileDeep => "hostile-deep",
            Preset::HostileMany => "hostile-many",
            Preset::HostileDtd => "hostile-dtd",
        }
    }

    /// Finds a preset by its name.
    pub fn from_name(name: &str) -> Option<Preset> {
        Preset::ALL.into_iter().find(|p| p.name() == name)
    }

    /// Whether this is one of the hostile presets (only for tests, not for normal use).
    pub fn is_hostile(self) -> bool {
        matches!(
            self,
            Preset::HostileHuge | Preset::HostileDeep | Preset::HostileMany | Preset::HostileDtd
        )
    }

    /// Builds the device with this friendly name. The uuids depend on the preset and the name.
    pub fn build(self, name: &str) -> DeviceSpec {
        let seed = format!("{}:{name}", self.name());
        match self {
            Preset::RendererFlat => flat(&seed, name).build(),
            Preset::BoxWithEmbedded => box_with_embedded(&seed, name),
            Preset::ZoneplayerStyle => zoneplayer(&seed, name),
            Preset::MediaServer => media_server(&seed, name),
            Preset::UrlbaseForeign => flat(&seed, name).url_base(UrlBase::Foreign).build(),
            Preset::UrlbaseAbsolute => flat(&seed, name).url_base(UrlBase::Own).build(),
            Preset::PrefixedNamespaces => flat(&seed, name)
                .namespaces(NamespaceStyle::Prefixed)
                .element_case(ElementCase::Odd)
                .build(),
            Preset::ForeignUrls => flat(&seed, name).foreign_urls(true).build(),
            Preset::NoName => no_name(&seed),
            Preset::QuirkyServices => quirky(&seed, name),
            Preset::HostileHuge => hostile_huge(&seed),
            Preset::HostileDeep => hostile_deep(&seed),
            Preset::HostileMany => hostile_many(&seed),
            Preset::HostileDtd => hostile_dtd(&seed),
        }
    }
}

fn base_renderer(name: &str) -> DeviceBuilder {
    DeviceBuilder::new(RENDERER)
        .name(name)
        .manufacturer(MANUFACTURER)
        .model("Speaker One", "S1")
        .model_description(MODEL_DESCRIPTION)
        .dlna_doc("DMR-1.50")
        .icon("image/png", 48, 48)
        .icon("image/png", 120, 120)
        .icon("image/jpeg", 48, 48)
        .icon("image/jpeg", 120, 120)
}

fn flat(seed: &str, name: &str) -> DescriptionBuilder {
    DescriptionBuilder::new(
        seed,
        base_renderer(name)
            .service(AV_TRANSPORT)
            .service(RENDERING_CONTROL)
            .service(CONNECTION_MANAGER)
            .service(PLAY_QUEUE)
            .service(QPLAY),
    )
    .keep_alive(true)
    .server_header("Linux")
    .last_modified("Thu, 01 Jan 1970 00:00:12 GMT")
}

fn box_with_embedded(seed: &str, name: &str) -> DeviceSpec {
    let node = |device_type: &str| {
        DeviceBuilder::new(device_type)
            .name(name)
            .manufacturer(MANUFACTURER)
            .model("Amp One", "A1")
    };
    let tree = node("urn:schemas-example-com:device:MultiRoomBox:1")
        .child(
            node(RENDERER)
                .service(AV_TRANSPORT)
                .service(CONNECTION_MANAGER)
                .service(RENDERING_CONTROL)
                .service(QPLAY),
        )
        .child(
            node("urn:schemas-example-com:device:RoomServices:1")
                .service("urn:schemas-example-com:service:ErrorHandler:1")
                .service("urn:schemas-example-com:service:ZoneControl:2")
                .service("urn:schemas-example-com:service:GroupControl:1"),
        )
        .child(
            node(SERVER)
                .model_description("Shares folders and files to other devices")
                .service(CONTENT_DIRECTORY)
                .service(CONNECTION_MANAGER),
        )
        .child(
            node("urn:schemas-example-com:device:Extra:1")
                .service("urn:schemas-example-com:service:Extra:1"),
        );
    DescriptionBuilder::new(seed, tree)
        .keep_alive(false)
        .server_header("LINUX UPnP/1.0 FakeBox/1.0")
        .build()
}

fn zoneplayer(seed: &str, name: &str) -> DeviceSpec {
    let node = |device_type: &str| {
        DeviceBuilder::new(device_type)
            .name(name)
            .manufacturer(MANUFACTURER)
            .model("Zone One", "Z1")
    };
    let tree = node("urn:schemas-upnp-org:device:ZonePlayer:1")
        .service("urn:schemas-upnp-org:service:ZoneGroupTopology:1")
        .service("urn:schemas-upnp-org:service:DeviceProperties:1")
        .child(
            node(SERVER)
                .service(CONTENT_DIRECTORY)
                .service(CONNECTION_MANAGER),
        )
        .child(
            node(RENDERER)
                .service(AV_TRANSPORT)
                .service(RENDERING_CONTROL)
                .service(CONNECTION_MANAGER)
                .service("urn:schemas-example-com:service:Queue:1"),
        );
    DescriptionBuilder::new(seed, tree)
        .description_path("/xml/device_description.xml")
        .paths(PathStyle::ZonePlayer)
        .server_header("Linux UPnP/1.0 FakeZone/1.0")
        .build()
}

fn media_server(seed: &str, name: &str) -> DeviceSpec {
    let tree = DeviceBuilder::new(SERVER)
        .name(name)
        .manufacturer(MANUFACTURER)
        .model("Fake Media Server", "M1")
        .model_description(MODEL_DESCRIPTION)
        .dlna_doc("DMS-1.50")
        .icon("image/png", 48, 48)
        .service(CONTENT_DIRECTORY)
        .service(CONNECTION_MANAGER)
        .service("urn:microsoft.com:service:X_MS_MediaReceiverRegistrar:1");
    DescriptionBuilder::new(seed, tree)
        .server_header("Fake/1.0 UPnP/1.0 FakeMediaServer/1.0")
        .build()
}

fn no_name(seed: &str) -> DeviceSpec {
    let tree = DeviceBuilder::new(RENDERER)
        .manufacturer(MANUFACTURER)
        .model("Speaker One", "S1")
        .service(AV_TRANSPORT)
        .service(RENDERING_CONTROL)
        .service(CONNECTION_MANAGER);
    DescriptionBuilder::new(seed, tree).build()
}

fn quirky(seed: &str, name: &str) -> DeviceSpec {
    let mut no_events = ServiceDef::new(RENDERING_CONTROL);
    no_events.events = EventUrl::Omitted;
    let mut empty_events = ServiceDef::new(CONNECTION_MANAGER);
    empty_events.events = EventUrl::Empty;
    let mut other_port = ServiceDef::new(PLAY_QUEUE);
    other_port.urls = ServiceUrls::AbsoluteOtherPort;
    let mut no_id = ServiceDef::new(QPLAY);
    no_id.service_id = false;
    let tree = base_renderer(name)
        .service(AV_TRANSPORT)
        .service_def(no_events)
        .service_def(empty_events)
        .service_def(other_port)
        .service_def(no_id);
    DescriptionBuilder::new(seed, tree)
        .element_case(ElementCase::Odd)
        .keep_alive(true)
        .build()
}

/// The start of a minimal hostile document, up to and including `<device>` with its identity.
fn raw_head(seed: &str) -> String {
    format!(
        "<?xml version=\"1.0\"?>\n<root xmlns=\"urn:schemas-upnp-org:device-1-0\">\n<device>\n\
         <deviceType>{RENDERER}</deviceType>\n<friendlyName>{seed}</friendlyName>\n\
         <UDN>uuid:{}</UDN>\n",
        uuid_from_seed(seed)
    )
}

fn hostile_huge(seed: &str) -> DeviceSpec {
    let mut xml = raw_head(seed);
    xml.push_str("<!-- ");
    xml.push_str(&"x".repeat(2 * 1024 * 1024));
    xml.push_str(" -->\n</device>\n</root>\n");
    DeviceSpec::raw(seed, RENDERER, xml)
}

fn hostile_deep(seed: &str) -> DeviceSpec {
    let depth = 200;
    let mut xml = raw_head(seed);
    xml.push_str(&"<x>".repeat(depth));
    xml.push_str(&"</x>".repeat(depth));
    xml.push_str("\n</device>\n</root>\n");
    DeviceSpec::raw(seed, RENDERER, xml)
}

fn hostile_many(seed: &str) -> DeviceSpec {
    let mut xml = raw_head(seed);
    for _ in 0..150_000 {
        xml.push_str("<e/>");
    }
    xml.push_str("\n</device>\n</root>\n");
    DeviceSpec::raw(seed, RENDERER, xml)
}

fn hostile_dtd(seed: &str) -> DeviceSpec {
    let mut xml =
        String::from("<?xml version=\"1.0\"?>\n<!DOCTYPE root [\n  <!ENTITY a0 \"lol\">\n");
    for level in 1..=9 {
        let _ = writeln!(
            xml,
            "  <!ENTITY a{level} \"{}\">",
            format!("&a{};", level - 1).repeat(10)
        );
    }
    let _ = write!(
        xml,
        "]>\n<root xmlns=\"urn:schemas-upnp-org:device-1-0\">\n<device>\n\
         <deviceType>{RENDERER}</deviceType>\n<friendlyName>&a9;</friendlyName>\n\
         <UDN>uuid:{}</UDN>\n</device>\n</root>\n",
        uuid_from_seed(seed)
    );
    DeviceSpec::raw(seed, RENDERER, xml)
}

#[cfg(test)]
mod tests {
    use super::*;
    use quick_xml::Reader;
    use quick_xml::events::Event;

    /// Reads the whole document; returns (elements, deepest nesting).
    fn scan(xml: &str) -> Result<(usize, usize), quick_xml::Error> {
        let mut reader = Reader::from_str(xml);
        let (mut elements, mut depth, mut deepest) = (0, 0usize, 0usize);
        loop {
            match reader.read_event()? {
                Event::Start(_) => {
                    elements += 1;
                    depth += 1;
                    deepest = deepest.max(depth);
                }
                Event::Empty(_) => elements += 1,
                Event::End(_) => depth -= 1,
                Event::Eof => return Ok((elements, deepest)),
                _ => {}
            }
        }
    }

    fn xml(preset: Preset) -> String {
        preset.build("Test Room").xml("127.0.0.1:4000")
    }

    #[test]
    fn names_are_unique_and_round_trip() {
        let mut names: Vec<&str> = Preset::ALL.iter().map(|p| p.name()).collect();
        for preset in Preset::ALL {
            assert_eq!(Preset::from_name(preset.name()), Some(preset));
        }
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Preset::ALL.len());
        assert_eq!(Preset::from_name("nope"), None);
        assert_eq!(Preset::ALL.iter().filter(|p| p.is_hostile()).count(), 4);
    }

    #[test]
    fn every_preset_builds_well_formed_xml() {
        for preset in Preset::ALL {
            let xml = xml(preset);
            let result = scan(&xml);
            assert!(result.is_ok(), "{}: {:?}", preset.name(), result.err());
        }
    }

    #[test]
    fn uuids_are_deterministic_and_depend_on_the_name() {
        for preset in Preset::ALL {
            let a = preset.build("Room A");
            assert_eq!(
                a.uuids(),
                preset.build("Room A").uuids(),
                "{}",
                preset.name()
            );
            assert_ne!(
                a.uuids(),
                preset.build("Room B").uuids(),
                "{}",
                preset.name()
            );
        }
        assert_ne!(
            Preset::RendererFlat.build("X").uuids(),
            Preset::MediaServer.build("X").uuids()
        );
    }

    #[test]
    fn the_flat_renderer() {
        let spec = Preset::RendererFlat.build("Test Room");
        assert_eq!(spec.uuids().len(), 1);
        assert_eq!(spec.device_types(), [RENDERER]);
        assert_eq!(spec.service_types().len(), 5);
        assert!(spec.keep_alive);
        assert_eq!(spec.server_header, "Linux");
        assert_eq!(
            spec.last_modified.as_deref(),
            Some("Thu, 01 Jan 1970 00:00:12 GMT")
        );
        let xml = xml(Preset::RendererFlat);
        assert!(xml.contains("DMR-1.50"));
        assert_eq!(xml.matches("<icon>").count(), 4);
        assert!(!xml.contains("URLBase"));
        assert!(xml.contains(MODEL_DESCRIPTION));
    }

    #[test]
    fn the_box_has_four_embedded_devices_sharing_one_name() {
        let spec = Preset::BoxWithEmbedded.build("Test Room");
        assert_eq!(spec.uuids().len(), 5);
        assert_eq!(spec.root.children.len(), 4);
        let types = spec.device_types();
        assert!(types.contains(&RENDERER.to_string()));
        assert!(types.contains(&SERVER.to_string()));
        assert_eq!(
            spec.root.services.len(),
            0,
            "the root has no services itself"
        );
        let renderer = spec
            .root
            .children
            .iter()
            .find(|n| n.device_type == RENDERER)
            .unwrap();
        assert_eq!(renderer.services.len(), 4);
        let server = spec
            .root
            .children
            .iter()
            .find(|n| n.device_type == SERVER)
            .unwrap();
        assert!(
            server
                .services
                .iter()
                .any(|s| s.service_type == CONTENT_DIRECTORY)
        );
        assert!(!spec.keep_alive);
        let xml = xml(Preset::BoxWithEmbedded);
        assert_eq!(
            xml.matches("<friendlyName>Test Room</friendlyName>")
                .count(),
            5
        );
        assert!(!xml.contains("URLBase"));
        // the uuids an SSDP search would find are the embedded ones, not the root's
        assert_ne!(renderer.uuid, spec.root.uuid);
    }

    #[test]
    fn the_zone_player_style_device() {
        let spec = Preset::ZoneplayerStyle.build("Test Room");
        assert_eq!(spec.description_path, "/xml/device_description.xml");
        assert_eq!(
            spec.root.device_type,
            "urn:schemas-upnp-org:device:ZonePlayer:1"
        );
        assert_eq!(spec.root.children.len(), 2);
        let xml = xml(Preset::ZoneplayerStyle);
        assert!(xml.contains("<controlURL>/MediaRenderer/AVTransport/Control</controlURL>"));
        assert!(xml.contains("<controlURL>/ZoneGroupTopology/Control</controlURL>"));
    }

    #[test]
    fn the_media_server() {
        let spec = Preset::MediaServer.build("Test Room");
        assert_eq!(spec.device_types(), [SERVER]);
        assert!(
            spec.service_types()
                .contains(&CONTENT_DIRECTORY.to_string())
        );
        assert!(xml(Preset::MediaServer).contains("DMS-1.50"));
    }

    #[test]
    fn url_and_namespace_variants() {
        assert!(xml(Preset::UrlbaseForeign).contains("<URLBase>http://192.0.2.77:9/</URLBase>"));
        assert!(xml(Preset::UrlbaseAbsolute).contains("<URLBase>http://127.0.0.1:4000/</URLBase>"));
        let prefixed = xml(Preset::PrefixedNamespaces);
        assert!(prefixed.contains("<d:Root xmlns:d="));
        assert!(prefixed.contains("<d:ControlUrl>"));
        let foreign = xml(Preset::ForeignUrls);
        assert!(foreign.contains("http://192.0.2.77"));
        assert!(foreign.contains("javascript:"));
        assert!(!xml(Preset::NoName).contains("friendlyName"));
    }

    #[test]
    fn the_quirky_services() {
        let xml = xml(Preset::QuirkyServices);
        assert!(
            xml.contains("<ServiceType>") || xml.contains("<serviceType>"),
            "{xml}"
        );
        assert!(
            xml.contains("<EventSubURL></EventSubURL>")
                || xml.contains("<eventSubUrl></eventSubUrl>")
                || xml.contains("<EventSubUrl></EventSubUrl>"),
            "an empty event url: {xml}"
        );
        assert!(
            xml.contains("http://127.0.0.1:4001/"),
            "another port of the same host"
        );
        let spec = Preset::QuirkyServices.build("Test Room");
        assert_eq!(spec.services().len(), 5);
        assert_eq!(
            spec.services()
                .iter()
                .filter(|s| s.service_id.is_none())
                .count(),
            1
        );
        assert_eq!(
            spec.services()
                .iter()
                .filter(|s| s.events != EventUrl::Normal)
                .count(),
            2
        );
        // 4 of the 5 services have an event url element (one omitted)
        assert_eq!(xml.to_ascii_lowercase().matches("<eventsuburl>").count(), 4);
    }

    #[test]
    fn the_hostile_presets_have_the_sizes_and_shapes_they_promise() {
        let huge = Preset::HostileHuge.build("h").xml("");
        assert!(huge.len() > 2 * 1024 * 1024 && huge.len() < 3 * 1024 * 1024);
        assert!(scan(&huge).is_ok());

        let (_, deepest) = scan(&Preset::HostileDeep.build("d").xml("")).unwrap();
        assert!(deepest >= 200, "nesting {deepest}");

        let many = Preset::HostileMany.build("m").xml("");
        let (elements, _) = scan(&many).unwrap();
        assert!(elements >= 150_000);
        assert!(
            many.len() < 1024 * 1024,
            "small enough that the element count is what matters"
        );

        let dtd = Preset::HostileDtd.build("t").xml("");
        assert!(
            dtd.len() < 2000,
            "a tiny file that expands hugely: {}",
            dtd.len()
        );
        assert!(dtd.contains("<!DOCTYPE") && dtd.contains("&a9;") && dtd.contains("<!ENTITY a9"));
        assert!(
            !dtd.contains("<friendlyName>lol"),
            "the entities are not expanded in the file"
        );
    }

    #[test]
    fn hostile_presets_still_announce_a_root_device() {
        for preset in Preset::ALL.into_iter().filter(|p| p.is_hostile()) {
            let spec = preset.build("x");
            assert_eq!(spec.uuids().len(), 1, "{}", preset.name());
            assert_eq!(spec.device_types(), [RENDERER]);
        }
    }
}
