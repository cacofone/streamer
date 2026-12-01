//! A builder for synthetic UPnP device description documents.
//!
//! ```
//! use streamer_testkit::xml::{DescriptionBuilder, DeviceBuilder};
//!
//! let spec = DescriptionBuilder::new(
//!     "test-room",
//!     DeviceBuilder::new("urn:schemas-upnp-org:device:MediaRenderer:1")
//!         .name("Test Room")
//!         .service("urn:schemas-upnp-org:service:AVTransport:1"),
//! )
//! .build();
//! assert_eq!(spec.uuids().len(), 1);
//! assert!(spec.xml("127.0.0.1:49152").contains("<friendlyName>Test Room</friendlyName>"));
//! ```

use std::fmt::Write;

/// How `<URLBase>` appears in the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UrlBase {
    /// No `URLBase` element (most devices).
    None,
    /// `URLBase` pointing at the device itself.
    Own,
    /// `URLBase` pointing at another host (a parser must ignore it).
    Foreign,
}

/// How service and icon URLs are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UrlStyle {
    /// `/path`
    Relative,
    /// `path` (no leading slash)
    RelativeNoSlash,
    /// `http://host:port/path` on the device itself
    Absolute,
}

/// Namespace usage of the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamespaceStyle {
    /// A default namespace (the standard form).
    Default,
    /// Every element has a prefix (`d:root`).
    Prefixed,
    /// No namespace declarations at all.
    None,
}

/// Capitalization of element names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElementCase {
    /// The names from the UPnP specification.
    Standard,
    /// Sloppy variants seen in the wild (`ControlUrl`, `FriendlyName`, `udn`).
    Odd,
}

/// How control, event and SCPD paths are laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathStyle {
    /// `/upnp/control/<node>/<Service>`
    Upnp,
    /// `/<Device>/<Service>/Control`, `/xml/<Service><version>.xml` (zone player style)
    ZonePlayer,
}

/// What a service says about its event URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventUrl {
    /// A normal `eventSubURL`.
    Normal,
    /// No `eventSubURL` element at all.
    Omitted,
    /// An empty `eventSubURL` element.
    Empty,
}

/// Special URL handling of one service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceUrls {
    /// As the document-wide [`UrlStyle`] says.
    Default,
    /// Absolute URLs on the device's host but on the **next port** (nothing listens there).
    AbsoluteOtherPort,
}

/// An icon of a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconDef {
    /// MIME type, for example `image/png`.
    pub mime_type: String,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// A service a device offers, before paths are assigned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceDef {
    /// The service type URN, for example `urn:schemas-upnp-org:service:AVTransport:1`.
    pub service_type: String,
    /// What the event URL looks like.
    pub events: EventUrl,
    /// Whether the `serviceId` element is written.
    pub service_id: bool,
    /// Special URL handling.
    pub urls: ServiceUrls,
}

impl ServiceDef {
    /// A normal service of this type.
    pub fn new(service_type: &str) -> ServiceDef {
        ServiceDef {
            service_type: service_type.to_string(),
            events: EventUrl::Normal,
            service_id: true,
            urls: ServiceUrls::Default,
        }
    }
}

/// Builds one device of the tree (the root or an embedded device).
#[derive(Debug, Clone)]
pub struct DeviceBuilder {
    device_type: String,
    name: Option<String>,
    manufacturer: Option<String>,
    model_name: Option<String>,
    model_number: Option<String>,
    model_description: Option<String>,
    dlna_docs: Vec<String>,
    icons: Vec<IconDef>,
    services: Vec<ServiceDef>,
    children: Vec<DeviceBuilder>,
}

impl DeviceBuilder {
    /// A device of this type (a URN such as `urn:schemas-upnp-org:device:MediaServer:1`).
    pub fn new(device_type: &str) -> DeviceBuilder {
        DeviceBuilder {
            device_type: device_type.to_string(),
            name: None,
            manufacturer: None,
            model_name: None,
            model_number: None,
            model_description: None,
            dlna_docs: Vec::new(),
            icons: Vec::new(),
            services: Vec::new(),
            children: Vec::new(),
        }
    }

    /// Sets the friendly name. Without one, no `friendlyName` element is written.
    pub fn name(mut self, name: &str) -> DeviceBuilder {
        self.name = Some(name.to_string());
        self
    }

    /// Sets the manufacturer.
    pub fn manufacturer(mut self, manufacturer: &str) -> DeviceBuilder {
        self.manufacturer = Some(manufacturer.to_string());
        self
    }

    /// Sets the model name and number.
    pub fn model(mut self, name: &str, number: &str) -> DeviceBuilder {
        self.model_name = Some(name.to_string());
        self.model_number = Some(number.to_string());
        self
    }

    /// Sets the model description.
    pub fn model_description(mut self, description: &str) -> DeviceBuilder {
        self.model_description = Some(description.to_string());
        self
    }

    /// Adds a `X_DLNADOC` value such as `DMR-1.50`.
    pub fn dlna_doc(mut self, doc: &str) -> DeviceBuilder {
        self.dlna_docs.push(doc.to_string());
        self
    }

    /// Adds an icon.
    pub fn icon(mut self, mime_type: &str, width: u32, height: u32) -> DeviceBuilder {
        self.icons.push(IconDef {
            mime_type: mime_type.to_string(),
            width,
            height,
        });
        self
    }

    /// Adds a normal service of this type.
    pub fn service(self, service_type: &str) -> DeviceBuilder {
        self.service_def(ServiceDef::new(service_type))
    }

    /// Adds a service with special properties.
    pub fn service_def(mut self, service: ServiceDef) -> DeviceBuilder {
        self.services.push(service);
        self
    }

    /// Adds an embedded device.
    pub fn child(mut self, child: DeviceBuilder) -> DeviceBuilder {
        self.children.push(child);
        self
    }
}

/// A service with its paths assigned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceSpec {
    /// The service type URN.
    pub service_type: String,
    /// The `serviceId`, if the document contains one.
    pub service_id: Option<String>,
    /// Path of the service description (SCPD) document.
    pub scpd_path: String,
    /// Path of the control URL.
    pub control_path: String,
    /// Path of the event subscription URL (also set when the element is omitted or empty).
    pub event_path: String,
    /// What the document says about the event URL.
    pub events: EventUrl,
    /// Special URL handling.
    pub urls: ServiceUrls,
}

/// A device of the tree with everything resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeSpec {
    /// The device's uuid (without the `uuid:` prefix).
    pub uuid: String,
    /// The device type URN.
    pub device_type: String,
    /// The friendly name, if the document has one.
    pub friendly_name: Option<String>,
    /// Manufacturer.
    pub manufacturer: Option<String>,
    /// Model name.
    pub model_name: Option<String>,
    /// Model number.
    pub model_number: Option<String>,
    /// Model description.
    pub model_description: Option<String>,
    /// `X_DLNADOC` values.
    pub dlna_docs: Vec<String>,
    /// Icons with their paths.
    pub icons: Vec<(IconDef, String)>,
    /// Services.
    pub services: Vec<ServiceSpec>,
    /// Embedded devices.
    pub children: Vec<NodeSpec>,
}

#[derive(Debug, Clone)]
struct Style {
    url_base: UrlBase,
    url_style: UrlStyle,
    namespaces: NamespaceStyle,
    case: ElementCase,
    foreign_urls: bool,
    presentation_url: Option<String>,
}

#[derive(Debug, Clone)]
enum Template {
    Built(Style),
    Raw(String),
}

/// A complete fake device: the description template plus how its HTTP side behaves.
#[derive(Debug, Clone)]
pub struct DeviceSpec {
    /// Path of the description document on the device's HTTP server.
    pub description_path: String,
    /// The root device.
    pub root: NodeSpec,
    /// Whether the HTTP server keeps connections open (`Connection: keep-alive`).
    pub keep_alive: bool,
    /// The HTTP and SSDP `SERVER` header.
    pub server_header: String,
    /// A `Last-Modified` header to send, if any.
    pub last_modified: Option<String>,
    template: Template,
}

impl DeviceSpec {
    /// A device whose description is exactly `xml` (for hostile documents).
    ///
    /// Only the root device is announced over SSDP.
    pub fn raw(name: &str, device_type: &str, xml: String) -> DeviceSpec {
        DeviceSpec {
            description_path: "/description.xml".to_string(),
            root: NodeSpec {
                uuid: uuid_from_seed(name),
                device_type: device_type.to_string(),
                friendly_name: Some(name.to_string()),
                manufacturer: None,
                model_name: None,
                model_number: None,
                model_description: None,
                dlna_docs: Vec::new(),
                icons: Vec::new(),
                services: Vec::new(),
                children: Vec::new(),
            },
            keep_alive: false,
            server_header: "fake-upnp".to_string(),
            last_modified: None,
            template: Template::Raw(xml),
        }
    }

    /// Every node of the tree, root first, then depth first.
    pub fn nodes(&self) -> Vec<&NodeSpec> {
        fn walk<'a>(node: &'a NodeSpec, out: &mut Vec<&'a NodeSpec>) {
            out.push(node);
            for child in &node.children {
                walk(child, out);
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &mut out);
        out
    }

    /// The uuids of all devices, root first.
    pub fn uuids(&self) -> Vec<String> {
        self.nodes().iter().map(|n| n.uuid.clone()).collect()
    }

    /// The device types of all devices.
    pub fn device_types(&self) -> Vec<String> {
        self.nodes().iter().map(|n| n.device_type.clone()).collect()
    }

    /// Every service of every device.
    pub fn services(&self) -> Vec<&ServiceSpec> {
        self.nodes()
            .iter()
            .flat_map(|n| n.services.iter())
            .collect()
    }

    /// Every service type of every device.
    pub fn service_types(&self) -> Vec<String> {
        self.services()
            .iter()
            .map(|s| s.service_type.clone())
            .collect()
    }

    /// The description document as served by a device whose HTTP server listens at
    /// `authority` (for example `127.0.0.1:49152`).
    pub fn xml(&self, authority: &str) -> String {
        match &self.template {
            Template::Raw(xml) => xml.clone(),
            Template::Built(style) => render(self, style, authority),
        }
    }
}

/// Builds a [`DeviceSpec`].
#[derive(Debug, Clone)]
pub struct DescriptionBuilder {
    seed: String,
    root: DeviceBuilder,
    description_path: String,
    style: Style,
    paths: PathStyle,
    keep_alive: bool,
    server_header: String,
    last_modified: Option<String>,
}

impl DescriptionBuilder {
    /// Starts a description. All uuids are derived from `seed`, so the same seed always gives
    /// the same uuids.
    pub fn new(seed: &str, root: DeviceBuilder) -> DescriptionBuilder {
        DescriptionBuilder {
            seed: seed.to_string(),
            root,
            description_path: "/description.xml".to_string(),
            style: Style {
                url_base: UrlBase::None,
                url_style: UrlStyle::Relative,
                namespaces: NamespaceStyle::Default,
                case: ElementCase::Standard,
                foreign_urls: false,
                presentation_url: None,
            },
            paths: PathStyle::Upnp,
            keep_alive: false,
            server_header: "fake-upnp/0 UPnP/1.1".to_string(),
            last_modified: None,
        }
    }

    /// Sets the path of the description document.
    pub fn description_path(mut self, path: &str) -> DescriptionBuilder {
        self.description_path = path.to_string();
        self
    }

    /// Sets how `URLBase` appears.
    pub fn url_base(mut self, url_base: UrlBase) -> DescriptionBuilder {
        self.style.url_base = url_base;
        self
    }

    /// Sets how URLs are written.
    pub fn url_style(mut self, url_style: UrlStyle) -> DescriptionBuilder {
        self.style.url_style = url_style;
        self
    }

    /// Sets the namespace usage.
    pub fn namespaces(mut self, namespaces: NamespaceStyle) -> DescriptionBuilder {
        self.style.namespaces = namespaces;
        self
    }

    /// Sets the capitalization of element names.
    pub fn element_case(mut self, case: ElementCase) -> DescriptionBuilder {
        self.style.case = case;
        self
    }

    /// Sets the layout of control, event and SCPD paths.
    pub fn paths(mut self, paths: PathStyle) -> DescriptionBuilder {
        self.paths = paths;
        self
    }

    /// Adds URLs on other hosts and a `javascript:` presentation URL (all must be rejected).
    pub fn foreign_urls(mut self, on: bool) -> DescriptionBuilder {
        self.style.foreign_urls = on;
        self
    }

    /// Sets the presentation URL (written as a URL according to the URL style).
    pub fn presentation_url(mut self, path: &str) -> DescriptionBuilder {
        self.style.presentation_url = Some(path.to_string());
        self
    }

    /// Sets whether the HTTP server keeps connections open.
    pub fn keep_alive(mut self, on: bool) -> DescriptionBuilder {
        self.keep_alive = on;
        self
    }

    /// Sets the `SERVER` header.
    pub fn server_header(mut self, header: &str) -> DescriptionBuilder {
        self.server_header = header.to_string();
        self
    }

    /// Sets a `Last-Modified` header value.
    pub fn last_modified(mut self, value: &str) -> DescriptionBuilder {
        self.last_modified = Some(value.to_string());
        self
    }

    /// Resolves uuids and paths and returns the finished spec.
    pub fn build(self) -> DeviceSpec {
        let mut counter = 0usize;
        let root = resolve(&self.root, &self.seed, self.paths, true, &mut counter);
        DeviceSpec {
            description_path: self.description_path,
            root,
            keep_alive: self.keep_alive,
            server_header: self.server_header,
            last_modified: self.last_modified,
            template: Template::Built(self.style),
        }
    }
}

fn resolve(
    builder: &DeviceBuilder,
    seed: &str,
    paths: PathStyle,
    is_root: bool,
    counter: &mut usize,
) -> NodeSpec {
    let index = *counter;
    *counter += 1;
    let uuid_seed = if is_root {
        seed.to_string()
    } else {
        format!("{seed}/device-{index}")
    };
    let label = if is_root {
        "root".to_string()
    } else {
        format!("dev{index}")
    };
    let kind = urn_name(&builder.device_type);

    let services = builder
        .services
        .iter()
        .map(|def| {
            let name = urn_name(&def.service_type);
            let version = urn_version(&def.service_type);
            let (control, event, scpd) = match paths {
                PathStyle::Upnp => (
                    format!("/upnp/control/{label}/{name}"),
                    format!("/upnp/event/{label}/{name}"),
                    format!("/upnp/scpd/{label}/{name}.xml"),
                ),
                PathStyle::ZonePlayer => {
                    let prefix = if is_root {
                        String::new()
                    } else {
                        format!("/{kind}")
                    };
                    (
                        format!("{prefix}/{name}/Control"),
                        format!("{prefix}/{name}/Event"),
                        format!("/xml/{name}{version}.xml"),
                    )
                }
            };
            ServiceSpec {
                service_type: def.service_type.clone(),
                service_id: def.service_id.then(|| service_id_for(&def.service_type)),
                scpd_path: scpd,
                control_path: control,
                event_path: event,
                events: def.events,
                urls: def.urls,
            }
        })
        .collect();

    let icons = builder
        .icons
        .iter()
        .enumerate()
        .map(|(n, icon)| {
            let extension = if icon.mime_type.contains("jpeg") {
                "jpg"
            } else {
                "png"
            };
            (icon.clone(), format!("/icon/{label}-{n}.{extension}"))
        })
        .collect();

    let children = builder
        .children
        .iter()
        .map(|child| resolve(child, seed, paths, false, counter))
        .collect();

    NodeSpec {
        uuid: uuid_from_seed(&uuid_seed),
        device_type: builder.device_type.clone(),
        friendly_name: builder.name.clone(),
        manufacturer: builder.manufacturer.clone(),
        model_name: builder.model_name.clone(),
        model_number: builder.model_number.clone(),
        model_description: builder.model_description.clone(),
        dlna_docs: builder.dlna_docs.clone(),
        icons,
        services,
        children,
    }
}

/// A deterministic, UUID-shaped identifier derived from a seed.
///
/// The same seed always gives the same value, on every platform and Rust version,
/// and the value is never a real device's uuid.
pub fn uuid_from_seed(seed: &str) -> String {
    fn fnv1a(bytes: &[u8], mut hash: u64) -> u64 {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash
    }
    let high = fnv1a(seed.as_bytes(), 0xcbf2_9ce4_8422_2325);
    let low = fnv1a(
        seed.as_bytes(),
        0x8422_2325_cbf2_9ce4 ^ high.rotate_left(17),
    );
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&high.to_be_bytes());
    bytes[8..].copy_from_slice(&low.to_be_bytes());
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// The name part of a URN: `urn:schemas-upnp-org:service:AVTransport:1` gives `AVTransport`.
pub fn urn_name(urn: &str) -> String {
    urn.split(':').nth(3).unwrap_or("Unknown").to_string()
}

/// The version part of a URN, 1 if it has none.
pub fn urn_version(urn: &str) -> u32 {
    urn.split(':')
        .nth(4)
        .and_then(|v| v.parse().ok())
        .unwrap_or(1)
}

fn service_id_for(service_type: &str) -> String {
    let domain = service_type.split(':').nth(1).unwrap_or("example-com");
    let domain = domain.strip_prefix("schemas-").unwrap_or(domain);
    format!("urn:{domain}:serviceId:{}", urn_name(service_type))
}

/// Escapes text for use inside an XML element.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

impl ElementCase {
    fn apply(self, name: &str) -> String {
        if self == ElementCase::Standard {
            return name.to_string();
        }
        if name == "UDN" {
            return "udn".to_string();
        }
        let (stem, url) = match name.strip_suffix("URL") {
            Some(stem) => (stem, "Url"),
            None => (name, ""),
        };
        let mut chars = stem.chars();
        let flipped: String = match chars.next() {
            Some(first) if first.is_uppercase() => first.to_lowercase().chain(chars).collect(),
            Some(first) => first.to_uppercase().chain(chars).collect(),
            None => String::new(),
        };
        format!("{flipped}{url}")
    }
}

struct Writer {
    out: String,
    namespaces: NamespaceStyle,
    case: ElementCase,
}

impl Writer {
    fn tag(&self, name: &str) -> String {
        let name = self.case.apply(name);
        if self.namespaces == NamespaceStyle::Prefixed {
            format!("d:{name}")
        } else {
            name
        }
    }

    fn open(&mut self, depth: usize, name: &str) {
        let tag = self.tag(name);
        let _ = writeln!(self.out, "{}<{tag}>", "  ".repeat(depth));
    }

    fn close(&mut self, depth: usize, name: &str) {
        let tag = self.tag(name);
        let _ = writeln!(self.out, "{}</{tag}>", "  ".repeat(depth));
    }

    fn text(&mut self, depth: usize, name: &str, text: &str) {
        let tag = self.tag(name);
        let _ = writeln!(
            self.out,
            "{}<{tag}>{}</{tag}>",
            "  ".repeat(depth),
            escape(text)
        );
    }

    fn empty(&mut self, depth: usize, name: &str) {
        let tag = self.tag(name);
        let _ = writeln!(self.out, "{}<{tag}></{tag}>", "  ".repeat(depth));
    }
}

fn authority_next_port(authority: &str) -> String {
    match authority.rsplit_once(':') {
        Some((host, port)) => {
            let next = port.parse::<u16>().map_or(1, |p| p.wrapping_add(1).max(1));
            format!("{host}:{next}")
        }
        None => authority.to_string(),
    }
}

fn url(style: UrlStyle, authority: &str, path: &str) -> String {
    match style {
        UrlStyle::Relative => path.to_string(),
        UrlStyle::RelativeNoSlash => path.trim_start_matches('/').to_string(),
        UrlStyle::Absolute => format!("http://{authority}{path}"),
    }
}

const FOREIGN_HOST: &str = "192.0.2.77";

fn render(spec: &DeviceSpec, style: &Style, authority: &str) -> String {
    let mut w = Writer {
        out: String::from("<?xml version=\"1.0\"?>\n"),
        namespaces: style.namespaces,
        case: style.case,
    };
    let root_tag = w.tag("root");
    match style.namespaces {
        NamespaceStyle::Default => {
            let _ = writeln!(
                w.out,
                "<{root_tag} xmlns=\"urn:schemas-upnp-org:device-1-0\" \
                 xmlns:dlna=\"urn:schemas-dlna-org:device-1-0\">"
            );
        }
        NamespaceStyle::Prefixed => {
            let _ = writeln!(
                w.out,
                "<{root_tag} xmlns:d=\"urn:schemas-upnp-org:device-1-0\" \
                 xmlns:dlna=\"urn:schemas-dlna-org:device-1-0\">"
            );
        }
        NamespaceStyle::None => {
            let _ = writeln!(w.out, "<{root_tag}>");
        }
    }
    w.open(1, "specVersion");
    w.text(2, "major", "1");
    w.text(2, "minor", "0");
    w.close(1, "specVersion");
    match style.url_base {
        UrlBase::None => {}
        UrlBase::Own => w.text(1, "URLBase", &format!("http://{authority}/")),
        UrlBase::Foreign => w.text(1, "URLBase", &format!("http://{FOREIGN_HOST}:9/")),
    }
    render_node(&mut w, &spec.root, style, authority, 1, true);
    let _ = writeln!(w.out, "</{root_tag}>");
    w.out
}

fn render_node(
    w: &mut Writer,
    node: &NodeSpec,
    style: &Style,
    authority: &str,
    depth: usize,
    is_root: bool,
) {
    let d = depth + 1;
    w.open(depth, "device");
    w.text(d, "deviceType", &node.device_type);
    if let Some(name) = &node.friendly_name {
        w.text(d, "friendlyName", name);
    }
    if let Some(manufacturer) = &node.manufacturer {
        w.text(d, "manufacturer", manufacturer);
    }
    if let Some(description) = &node.model_description {
        w.text(d, "modelDescription", description);
    }
    if let Some(model) = &node.model_name {
        w.text(d, "modelName", model);
    }
    if let Some(number) = &node.model_number {
        w.text(d, "modelNumber", number);
    }
    // Synthetic identifiers that a parser must not keep.
    w.text(d, "serialNumber", "SN-0000000000");
    w.text(d, "UPC", "000000000000");
    w.text(d, "UDN", &format!("uuid:{}", node.uuid));
    for doc in &node.dlna_docs {
        let tag = if style.namespaces == NamespaceStyle::None {
            "X_DLNADOC".to_string()
        } else {
            "dlna:X_DLNADOC".to_string()
        };
        let _ = writeln!(w.out, "{}<{tag}>{}</{tag}>", "  ".repeat(d), escape(doc));
    }
    if !node.icons.is_empty() {
        w.open(d, "iconList");
        for (n, (icon, path)) in node.icons.iter().enumerate() {
            w.open(d + 1, "icon");
            w.text(d + 2, "mimetype", &icon.mime_type);
            w.text(d + 2, "width", &icon.width.to_string());
            w.text(d + 2, "height", &icon.height.to_string());
            w.text(d + 2, "depth", "24");
            let icon_url = if style.foreign_urls && is_root && n == 0 {
                format!("http://{FOREIGN_HOST}/icon.png")
            } else {
                url(style.url_style, authority, path)
            };
            w.text(d + 2, "url", &icon_url);
            w.close(d + 1, "icon");
        }
        w.close(d, "iconList");
    }
    if !node.services.is_empty() {
        w.open(d, "serviceList");
        for (n, service) in node.services.iter().enumerate() {
            render_service(w, service, style, authority, d + 1, is_root && n == 0);
        }
        w.close(d, "serviceList");
    }
    if !node.children.is_empty() {
        w.open(d, "deviceList");
        for child in &node.children {
            render_node(w, child, style, authority, d + 1, false);
        }
        w.close(d, "deviceList");
    }
    if is_root {
        if style.foreign_urls {
            w.text(d, "presentationURL", "javascript:alert(1)");
        } else if let Some(path) = &style.presentation_url {
            w.text(d, "presentationURL", &url(style.url_style, authority, path));
        }
    }
    w.close(depth, "device");
}

fn render_service(
    w: &mut Writer,
    service: &ServiceSpec,
    style: &Style,
    authority: &str,
    depth: usize,
    first_of_root: bool,
) {
    let d = depth + 1;
    let (url_style, host) = match service.urls {
        ServiceUrls::Default => (style.url_style, authority.to_string()),
        ServiceUrls::AbsoluteOtherPort => (UrlStyle::Absolute, authority_next_port(authority)),
    };
    let make = |path: &str| -> String {
        if style.foreign_urls && first_of_root {
            format!("http://{FOREIGN_HOST}:8080{path}")
        } else {
            url(url_style, &host, path)
        }
    };
    w.open(depth, "service");
    w.text(d, "serviceType", &service.service_type);
    if let Some(id) = &service.service_id {
        w.text(d, "serviceId", id);
    }
    w.text(d, "SCPDURL", &make(&service.scpd_path));
    w.text(d, "controlURL", &make(&service.control_path));
    match service.events {
        EventUrl::Normal => w.text(d, "eventSubURL", &make(&service.event_path)),
        EventUrl::Empty => w.empty(d, "eventSubURL"),
        EventUrl::Omitted => {}
    }
    w.close(depth, "service");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn renderer() -> DeviceBuilder {
        DeviceBuilder::new("urn:schemas-upnp-org:device:MediaRenderer:1")
            .name("Test <Room> & Co")
            .manufacturer("Example Audio")
            .model("Speaker One", "S1")
            .dlna_doc("DMR-1.50")
            .icon("image/png", 48, 48)
            .icon("image/jpeg", 120, 120)
            .service("urn:schemas-upnp-org:service:AVTransport:1")
            .service("urn:schemas-example-com:service:PlayQueue:2")
    }

    #[test]
    fn uuids_are_deterministic_and_shaped_like_uuids() {
        let a = uuid_from_seed("room");
        assert_eq!(a, uuid_from_seed("room"));
        assert_ne!(a, uuid_from_seed("room2"));
        let parts: Vec<&str> = a.split('-').collect();
        assert_eq!(
            parts.iter().map(|p| p.len()).collect::<Vec<_>>(),
            [8, 4, 4, 4, 12]
        );
        assert!(parts[2].starts_with('4'), "version nibble: {a}");
        assert!(a.chars().all(|c| c == '-' || c.is_ascii_hexdigit()));
        // pinned, so that a change of the algorithm is noticed
        assert_eq!(
            uuid_from_seed("room"),
            "a355141f-f0c4-4eda-8d07-db50c3cb40c5"
        );
    }

    #[test]
    fn urn_helpers() {
        let urn = "urn:schemas-upnp-org:service:AVTransport:3";
        assert_eq!(urn_name(urn), "AVTransport");
        assert_eq!(urn_version(urn), 3);
        assert_eq!(urn_version("urn:x:service:Y"), 1);
        assert_eq!(urn_name("garbage"), "Unknown");
        assert_eq!(service_id_for(urn), "urn:upnp-org:serviceId:AVTransport");
        assert_eq!(
            service_id_for("urn:schemas-example-com:service:Q:1"),
            "urn:example-com:serviceId:Q"
        );
    }

    #[test]
    fn a_flat_device_renders_the_expected_elements() {
        let spec = DescriptionBuilder::new("t", renderer()).build();
        let xml = spec.xml("127.0.0.1:4000");
        assert!(xml.starts_with(
            "<?xml version=\"1.0\"?>\n<root xmlns=\"urn:schemas-upnp-org:device-1-0\""
        ));
        assert!(xml.contains("<friendlyName>Test &lt;Room&gt; &amp; Co</friendlyName>"));
        assert!(
            xml.contains("<deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType>")
        );
        assert!(xml.contains(&format!("<UDN>uuid:{}</UDN>", spec.root.uuid)));
        assert!(xml.contains("<dlna:X_DLNADOC>DMR-1.50</dlna:X_DLNADOC>"));
        assert!(xml.contains("<serviceId>urn:upnp-org:serviceId:AVTransport</serviceId>"));
        assert!(xml.contains("<controlURL>/upnp/control/root/AVTransport</controlURL>"));
        assert!(xml.contains("<eventSubURL>/upnp/event/root/PlayQueue</eventSubURL>"));
        assert!(xml.contains("<url>/icon/root-0.png</url>"));
        assert!(xml.contains("<url>/icon/root-1.jpg</url>"));
        assert!(!xml.contains("URLBase"));
        assert_eq!(spec.uuids().len(), 1);
        assert_eq!(spec.service_types().len(), 2);
    }

    #[test]
    fn embedded_devices_have_their_own_uuids_and_paths() {
        let tree = DeviceBuilder::new("urn:schemas-example-com:device:Box:1")
            .name("Box")
            .child(
                DeviceBuilder::new("urn:schemas-upnp-org:device:MediaRenderer:1")
                    .service("urn:schemas-upnp-org:service:AVTransport:1"),
            )
            .child(
                DeviceBuilder::new("urn:schemas-upnp-org:device:MediaServer:1")
                    .service("urn:schemas-upnp-org:service:ContentDirectory:1"),
            );
        let spec = DescriptionBuilder::new("box", tree).build();
        let uuids = spec.uuids();
        assert_eq!(uuids.len(), 3);
        assert_eq!(
            uuids.iter().collect::<std::collections::HashSet<_>>().len(),
            3
        );
        let xml = spec.xml("h:1");
        assert!(xml.contains("<deviceList>"));
        assert!(xml.contains("/upnp/control/dev1/AVTransport"));
        assert!(xml.contains("/upnp/control/dev2/ContentDirectory"));
        // seeds give the same tree every time
        let again = DescriptionBuilder::new(
            "box",
            DeviceBuilder::new("urn:schemas-example-com:device:Box:1")
                .child(DeviceBuilder::new(
                    "urn:schemas-upnp-org:device:MediaRenderer:1",
                ))
                .child(DeviceBuilder::new(
                    "urn:schemas-upnp-org:device:MediaServer:1",
                )),
        )
        .build();
        assert_eq!(again.uuids(), uuids);
    }

    #[test]
    fn url_base_and_url_styles() {
        let base = |url_base, url_style| {
            DescriptionBuilder::new("t", renderer())
                .url_base(url_base)
                .url_style(url_style)
                .build()
                .xml("127.0.0.1:4000")
        };
        assert!(
            base(UrlBase::Own, UrlStyle::Relative)
                .contains("<URLBase>http://127.0.0.1:4000/</URLBase>")
        );
        assert!(
            base(UrlBase::Foreign, UrlStyle::Relative)
                .contains("<URLBase>http://192.0.2.77:9/</URLBase>")
        );
        assert!(
            base(UrlBase::None, UrlStyle::RelativeNoSlash)
                .contains("<controlURL>upnp/control/root/AVTransport</controlURL>")
        );
        assert!(base(UrlBase::None, UrlStyle::Absolute).contains(
            "<controlURL>http://127.0.0.1:4000/upnp/control/root/AVTransport</controlURL>"
        ));
    }

    #[test]
    fn namespace_and_case_variants() {
        let prefixed = DescriptionBuilder::new("t", renderer())
            .namespaces(NamespaceStyle::Prefixed)
            .element_case(ElementCase::Odd)
            .build()
            .xml("h:1");
        assert!(prefixed.contains("<d:Root xmlns:d="), "{prefixed}");
        assert!(prefixed.contains("<d:FriendlyName>"));
        assert!(prefixed.contains("<d:ControlUrl>"));
        assert!(
            prefixed.contains("<d:scpdUrl>")
                || prefixed.contains("<d:SCPDUrl>")
                || prefixed.contains("<d:sCPDUrl>")
        );
        assert!(prefixed.contains("<d:udn>"));
        assert!(!prefixed.contains("<d:controlURL>"));

        let none = DescriptionBuilder::new("t", renderer())
            .namespaces(NamespaceStyle::None)
            .build()
            .xml("h:1");
        assert!(none.contains("<root>\n"));
        assert!(!none.contains("xmlns"));
        assert!(none.contains("<X_DLNADOC>DMR-1.50</X_DLNADOC>"));
    }

    #[test]
    fn service_quirks() {
        let mut no_events = ServiceDef::new("urn:schemas-upnp-org:service:RenderingControl:1");
        no_events.events = EventUrl::Omitted;
        let mut empty_events = ServiceDef::new("urn:schemas-upnp-org:service:ConnectionManager:1");
        empty_events.events = EventUrl::Empty;
        let mut other_port = ServiceDef::new("urn:schemas-example-com:service:PlayQueue:1");
        other_port.urls = ServiceUrls::AbsoluteOtherPort;
        let mut no_id = ServiceDef::new("urn:schemas-example-com:service:QPlay:1");
        no_id.service_id = false;
        let spec = DescriptionBuilder::new(
            "t",
            DeviceBuilder::new("urn:schemas-upnp-org:device:MediaRenderer:1")
                .name("Quirky")
                .service_def(no_events)
                .service_def(empty_events)
                .service_def(other_port)
                .service_def(no_id),
        )
        .build();
        let xml = spec.xml("127.0.0.1:4000");
        // two services have a normal event URL and one has an empty one; one has none
        assert_eq!(xml.matches("<eventSubURL>").count(), 3, "{xml}");
        assert_eq!(xml.matches("<eventSubURL></eventSubURL>").count(), 1);
        assert!(xml.contains(
            "<controlURL>http://127.0.0.1:4001/upnp/control/root/PlayQueue</controlURL>"
        ));
        assert_eq!(xml.matches("<serviceId>").count(), 3);
    }

    #[test]
    fn foreign_urls_are_foreign() {
        let spec = DescriptionBuilder::new("t", renderer())
            .foreign_urls(true)
            .build();
        let xml = spec.xml("127.0.0.1:4000");
        assert!(xml.contains("<url>http://192.0.2.77/icon.png</url>"));
        assert!(xml.contains("http://192.0.2.77:8080/upnp/control/root/AVTransport"));
        assert!(xml.contains("<presentationURL>javascript:alert(1)</presentationURL>"));
    }

    #[test]
    fn a_missing_name_is_really_missing() {
        let spec = DescriptionBuilder::new(
            "t",
            DeviceBuilder::new("urn:schemas-upnp-org:device:MediaRenderer:1").model("Speaker", "1"),
        )
        .build();
        let xml = spec.xml("h:1");
        assert!(!xml.contains("friendlyName"));
        assert!(xml.contains("<modelName>Speaker</modelName>"));
    }

    #[test]
    fn zone_player_paths() {
        let tree = DeviceBuilder::new("urn:schemas-upnp-org:device:ZonePlayer:1")
            .service("urn:schemas-upnp-org:service:ZoneGroupTopology:1")
            .child(
                DeviceBuilder::new("urn:schemas-upnp-org:device:MediaRenderer:1")
                    .service("urn:schemas-upnp-org:service:AVTransport:1"),
            );
        let spec = DescriptionBuilder::new("z", tree)
            .paths(PathStyle::ZonePlayer)
            .description_path("/xml/device_description.xml")
            .build();
        let xml = spec.xml("h:1");
        assert!(xml.contains("<controlURL>/ZoneGroupTopology/Control</controlURL>"));
        assert!(xml.contains("<controlURL>/MediaRenderer/AVTransport/Control</controlURL>"));
        assert!(xml.contains("<SCPDURL>/xml/AVTransport1.xml</SCPDURL>"));
        assert_eq!(spec.description_path, "/xml/device_description.xml");
    }

    #[test]
    fn serial_numbers_are_synthetic() {
        let xml = DescriptionBuilder::new("t", renderer()).build().xml("h:1");
        assert!(xml.contains("<serialNumber>SN-0000000000</serialNumber>"));
        assert!(xml.contains("<UPC>000000000000</UPC>"));
    }

    #[test]
    fn raw_documents_are_served_as_they_are() {
        let spec = DeviceSpec::raw("raw", "urn:x:device:Y:1", "<not-xml".to_string());
        assert_eq!(spec.xml("h:1"), "<not-xml");
        assert_eq!(spec.uuids().len(), 1);
    }
}
