//! Parsing device description documents (pure, no I/O).
//!
//! XML library: `roxmltree`. It was compared with `quick-xml` (0.42) before writing this file:
//!
//! | Check | roxmltree 0.21 | quick-xml 0.42 |
//! | --- | --- | --- |
//! | billion-laughs DTD | refused by option (`allow_dtd: false`), 80 µs | not expanded, but passes silently |
//! | 150000 elements | refused by `nodes_limit`, 11 ms | reads all, 147 ms, we would count |
//! | 200 levels, 256 KiB stack | parsed fine | fine |
//! | empty, truncated, not XML | error | `Ok` (we would have to detect it) |
//! | text with CDATA and entities | one string | several events to join |
//! | extra crates | 1 (`memchr`, shared) | 1 (`memchr`, shared) |
//! | licenses | MIT OR Apache-2.0 | MIT |
//!
//! A DOM also makes case-insensitive child lookup and the device tree short. Do not add a
//! second XML library.
//!
//! Input is untrusted: sizes, depth and element counts are bounded before the walk starts, all
//! strings are cleaned of control characters and truncated, `serialNumber` and `UPC` are never
//! read, and a bad service or icon is dropped without failing the document.

use roxmltree::{Document, Node, ParsingOptions};
use tracing::debug;
use url::Url;

use super::error::DescriptionError;
use super::types::{DeviceDescription, DeviceNode, Icon, Service, ServiceKind};
use super::url::{MAX_URL_LEN, base_url, resolve};
use crate::ssdp::DeviceKind;

/// The largest document accepted, in bytes.
pub(crate) const MAX_DOCUMENT_BYTES: usize = 1024 * 1024;
const MAX_DEPTH: usize = 32;
const MAX_ELEMENTS: usize = 5000;
/// roxmltree counts every node (text, comments), so this is roomier than `MAX_ELEMENTS`.
const MAX_NODES: u32 = 40_000;
const MAX_DEVICES: usize = 32;
const MAX_DEVICE_DEPTH: usize = 5;
const MAX_SERVICES: usize = 64;
const MAX_ICONS: usize = 16;
const MAX_DLNA_DOCS: usize = 8;
const MAX_NAME: usize = 256;
const MAX_MIME: usize = 64;
const MAX_UDN: usize = 100;

/// Parses a description document fetched from `location`.
///
/// Relative URLs are resolved against `<URLBase>` when it is a valid `http` URL, otherwise
/// against `location`.
pub fn parse_description(
    xml: &[u8],
    location: &Url,
) -> Result<DeviceDescription, DescriptionError> {
    if xml.len() > MAX_DOCUMENT_BYTES {
        return Err(DescriptionError::TooLarge);
    }
    let text = decode(xml);
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_NODES,
        ..ParsingOptions::default()
    };
    let document = Document::parse_with_options(&text, options).map_err(map_error)?;
    check_shape(&document)?;

    let root = document.root_element();
    if !named(root, "root") {
        return Err(DescriptionError::InvalidXml(
            "the document element is not <root>".to_string(),
        ));
    }
    let device = child(root, "device").ok_or(DescriptionError::MissingDevice)?;
    let url_base = child(root, "URLBase").map(text_of);
    let base = base_url(location, url_base.as_deref());

    let mut context = Context {
        location: location.clone(),
        base,
        devices: 0,
    };
    let root_node = context
        .device(device, 1)?
        .ok_or(DescriptionError::MissingUdn)?;
    Ok(DeviceDescription {
        location: location.to_string(),
        spec_version: spec_version(root),
        root: root_node,
    })
}

/// Strips a BOM and decodes UTF-8, falling back to ISO-8859-1 (every byte is the code point of
/// the same value).
fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    }
}

fn map_error(error: roxmltree::Error) -> DescriptionError {
    use roxmltree::Error;
    match error {
        Error::NodesLimitReached | Error::EntityReferenceLoop(_) => DescriptionError::TooComplex,
        Error::DtdDetected => DescriptionError::InvalidXml("DTDs are not allowed".to_string()),
        // the messages of the library quote names from the document; give the position only
        other => {
            let pos = other.pos();
            DescriptionError::InvalidXml(format!(
                "not well-formed at line {} column {}",
                pos.row, pos.col
            ))
        }
    }
}

/// Bounds the element count and the nesting depth before anything walks the tree.
fn check_shape(document: &Document<'_>) -> Result<(), DescriptionError> {
    let mut elements = 0usize;
    for node in document.descendants().filter(|n| n.is_element()) {
        elements += 1;
        // `take` keeps this cheap even for a document nested a thousand levels deep
        let depth = node.ancestors().take(MAX_DEPTH + 2).count();
        if elements > MAX_ELEMENTS || depth > MAX_DEPTH + 1 {
            return Err(DescriptionError::TooComplex);
        }
    }
    Ok(())
}

fn named(node: Node<'_, '_>, name: &str) -> bool {
    node.is_element() && node.tag_name().name().eq_ignore_ascii_case(name)
}

/// The first child element with this local name (any case, any namespace).
fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.children().find(|c| named(*c, name))
}

fn children<'a, 'input>(
    node: Node<'a, 'input>,
    name: &'a str,
) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children().filter(move |c| named(*c, name))
}

/// All text directly inside the element, concatenated.
fn text_of(node: Node<'_, '_>) -> String {
    node.children()
        .filter(|c| c.is_text())
        .filter_map(|c| c.text())
        .collect()
}

fn clean(text: &str, max_chars: usize) -> String {
    let without_controls: String = text.chars().filter(|c| !c.is_control()).collect();
    truncate(without_controls.trim(), max_chars)
}

fn truncate(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

/// A cleaned text child, or `None` when absent or empty.
fn field(node: Node<'_, '_>, name: &str, max_chars: usize) -> Option<String> {
    let value = clean(&text_of(child(node, name)?), max_chars);
    (!value.is_empty()).then_some(value)
}

fn number(node: Node<'_, '_>, name: &str) -> Option<u32> {
    clean(&text_of(child(node, name)?), 16).parse().ok()
}

fn spec_version(root: Node<'_, '_>) -> Option<(u32, u32)> {
    let spec = child(root, "specVersion")?;
    Some((number(spec, "major")?, number(spec, "minor")?))
}

struct Context {
    location: Url,
    base: Url,
    devices: usize,
}

impl Context {
    /// Parses one `<device>`. `Ok(None)` means "no valid UDN".
    fn device(
        &mut self,
        element: Node<'_, '_>,
        depth: usize,
    ) -> Result<Option<DeviceNode>, DescriptionError> {
        if depth > MAX_DEVICE_DEPTH {
            return Err(DescriptionError::TooComplex);
        }
        let Some(uuid) = udn(element) else {
            return Ok(None);
        };
        self.devices += 1;
        if self.devices > MAX_DEVICES {
            return Err(DescriptionError::TooComplex);
        }

        let device_type = field(element, "deviceType", MAX_NAME).unwrap_or_default();
        let manufacturer = field(element, "manufacturer", MAX_NAME);
        let model_name = field(element, "modelName", MAX_NAME);
        let friendly_name = field(element, "friendlyName", MAX_NAME)
            .or_else(|| model_name.clone())
            .or_else(|| manufacturer.clone())
            .unwrap_or_else(|| "Unknown device".to_string());

        let mut node = DeviceNode {
            kind: DeviceKind::from_target(&device_type),
            uuid,
            device_type,
            friendly_name,
            manufacturer,
            manufacturer_url: field(element, "manufacturerURL", MAX_URL_LEN),
            model_name,
            model_number: field(element, "modelNumber", MAX_NAME),
            model_description: field(element, "modelDescription", MAX_NAME),
            model_url: field(element, "modelURL", MAX_URL_LEN),
            presentation_url: child(element, "presentationURL")
                .and_then(|n| resolve(&self.location, &self.base, &text_of(n)))
                .map(String::from),
            dlna_docs: children(element, "X_DLNADOC")
                .map(|n| clean(&text_of(n), MAX_NAME))
                .filter(|v| !v.is_empty())
                .take(MAX_DLNA_DOCS)
                .collect(),
            icons: self.icons(element),
            services: self.services(element),
            devices: Vec::new(),
        };

        if let Some(list) = child(element, "deviceList") {
            for embedded in children(list, "device") {
                match self.device(embedded, depth + 1)? {
                    Some(inner) => node.devices.push(inner),
                    None => debug!("skipped an embedded device without a valid UDN"),
                }
            }
        }
        Ok(Some(node))
    }

    fn icons(&self, element: Node<'_, '_>) -> Vec<Icon> {
        let Some(list) = child(element, "iconList") else {
            return Vec::new();
        };
        let mut icons = Vec::new();
        for icon in children(list, "icon") {
            if icons.len() == MAX_ICONS {
                debug!("too many icons, the rest is ignored");
                break;
            }
            let mime_type = field(icon, "mimetype", MAX_MIME);
            let url =
                child(icon, "url").and_then(|n| resolve(&self.location, &self.base, &text_of(n)));
            let (Some(mime_type), Some(url)) = (mime_type, url) else {
                debug!("dropped an icon without mime type or usable URL");
                continue;
            };
            icons.push(Icon {
                mime_type,
                width: number(icon, "width"),
                height: number(icon, "height"),
                depth: number(icon, "depth"),
                url: url.into(),
            });
        }
        icons
    }

    fn services(&self, element: Node<'_, '_>) -> Vec<Service> {
        let Some(list) = child(element, "serviceList") else {
            return Vec::new();
        };
        let mut services = Vec::new();
        for service in children(list, "service") {
            if services.len() == MAX_SERVICES {
                debug!("too many services, the rest is ignored");
                break;
            }
            let service_type = field(service, "serviceType", MAX_NAME).unwrap_or_default();
            let resolved = |name: &str| {
                child(service, name).and_then(|n| resolve(&self.location, &self.base, &text_of(n)))
            };
            let (scpd, control) = (resolved("SCPDURL"), resolved("controlURL"));
            let (Some(scpd), Some(control), false) = (scpd, control, service_type.is_empty())
            else {
                debug!("dropped a service with a missing type or unusable URL");
                continue;
            };
            let (kind, version) = ServiceKind::from_service_type(&service_type);
            services.push(Service {
                service_type,
                kind,
                version,
                service_id: field(service, "serviceId", MAX_NAME).unwrap_or_default(),
                scpd_url: scpd.into(),
                control_url: control.into(),
                event_sub_url: resolved("eventSubURL").map(String::from),
            });
        }
        services
    }
}

/// The `UDN` without its `uuid:` prefix, if it is valid.
fn udn(element: Node<'_, '_>) -> Option<String> {
    let value = clean(&text_of(child(element, "UDN")?), MAX_UDN + 8);
    let stripped = match value.get(..5) {
        Some(prefix) if prefix.eq_ignore_ascii_case("uuid:") => value[5..].trim().to_string(),
        _ => value,
    };
    (!stripped.is_empty() && stripped.chars().count() <= MAX_UDN).then_some(stripped)
}
