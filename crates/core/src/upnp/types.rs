//! The parsed form of a device description.

use serde::Serialize;

use crate::ssdp::DeviceKind;

const SERVICE_URN: &str = "urn:schemas-upnp-org:service:";

/// A parsed device description document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeviceDescription {
    /// The URL the document was fetched from.
    pub location: String,
    /// `specVersion` as (major, minor), when both parse.
    pub spec_version: Option<(u32, u32)>,
    /// The root device; embedded devices are in [`DeviceNode::devices`].
    pub root: DeviceNode,
}

/// One device of the tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeviceNode {
    /// The `UDN` without the `uuid:` prefix.
    pub uuid: String,
    /// The device type URN, or empty when the document has none.
    pub device_type: String,
    /// Media server, media renderer or other, from the device type.
    pub kind: DeviceKind,
    /// A name to show; never empty (falls back to the model name, the manufacturer, then
    /// `Unknown device`).
    pub friendly_name: String,
    /// The manufacturer.
    pub manufacturer: Option<String>,
    /// The manufacturer's web page (text only, not resolved).
    pub manufacturer_url: Option<String>,
    /// The model name.
    pub model_name: Option<String>,
    /// The model number.
    pub model_number: Option<String>,
    /// The model description.
    pub model_description: Option<String>,
    /// The model's web page (text only, not resolved).
    pub model_url: Option<String>,
    /// The device's own web page, absolute, or `None`.
    pub presentation_url: Option<String>,
    /// `X_DLNADOC` values such as `DMR-1.50`.
    pub dlna_docs: Vec<String>,
    /// Icons, in document order.
    pub icons: Vec<Icon>,
    /// Services of this device (not of embedded devices).
    pub services: Vec<Service>,
    /// Embedded devices.
    pub devices: Vec<DeviceNode>,
}

/// An icon of a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Icon {
    /// The mime type, for example `image/png`.
    pub mime_type: String,
    /// Width in pixels.
    pub width: Option<u32>,
    /// Height in pixels.
    pub height: Option<u32>,
    /// Color depth in bits.
    pub depth: Option<u32>,
    /// Absolute URL.
    pub url: String,
}

/// A service of a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Service {
    /// The service type URN including the version.
    pub service_type: String,
    /// The standard service this is, ignoring the version.
    pub kind: ServiceKind,
    /// The version from the URN; 1 when it cannot be read.
    pub version: u32,
    /// The `serviceId`, possibly empty (some devices omit it).
    pub service_id: String,
    /// Absolute URL of the service description.
    pub scpd_url: String,
    /// Absolute URL for control requests.
    pub control_url: String,
    /// Absolute URL for event subscriptions; `None` when the service has no events.
    pub event_sub_url: Option<String>,
}

/// The standard services this program uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ServiceKind {
    /// Browsing a media library.
    ContentDirectory,
    /// Negotiating protocols between server and renderer.
    ConnectionManager,
    /// Playback transport of a renderer.
    AVTransport,
    /// Volume and similar settings of a renderer.
    RenderingControl,
    /// Anything else, including services of other vendors.
    Other,
}

impl ServiceKind {
    /// Reads the kind and version from a service type URN. Only the standard domain
    /// (`urn:schemas-upnp-org:service:`) counts; the match is case-insensitive.
    pub fn from_service_type(service_type: &str) -> (ServiceKind, u32) {
        let trimmed = service_type.trim();
        let lower = trimmed.to_ascii_lowercase();
        let Some(rest) = lower.strip_prefix(SERVICE_URN) else {
            return (ServiceKind::Other, version_of(trimmed));
        };
        let (name, _) = rest.split_once(':').unwrap_or((rest, ""));
        let kind = match name {
            "contentdirectory" => ServiceKind::ContentDirectory,
            "connectionmanager" => ServiceKind::ConnectionManager,
            "avtransport" => ServiceKind::AVTransport,
            "renderingcontrol" => ServiceKind::RenderingControl,
            _ => ServiceKind::Other,
        };
        (kind, version_of(trimmed))
    }
}

fn version_of(service_type: &str) -> u32 {
    service_type
        .rsplit(':')
        .next()
        .and_then(|last| last.parse().ok())
        .unwrap_or(1)
}

impl DeviceDescription {
    /// The node with this uuid anywhere in the tree (root first, then depth first).
    /// The comparison ignores case.
    pub fn find(&self, uuid: &str) -> Option<&DeviceNode> {
        self.nodes()
            .into_iter()
            .find(|node| node.uuid.eq_ignore_ascii_case(uuid.trim()))
    }

    /// Every node of the tree, root first, then depth first.
    pub fn nodes(&self) -> Vec<&DeviceNode> {
        fn walk<'a>(node: &'a DeviceNode, out: &mut Vec<&'a DeviceNode>) {
            out.push(node);
            for child in &node.devices {
                walk(child, out);
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &mut out);
        out
    }
}

impl DeviceNode {
    /// The first service of this kind on this node (not on embedded devices).
    pub fn service(&self, kind: ServiceKind) -> Option<&Service> {
        self.services.iter().find(|service| service.kind == kind)
    }
}
