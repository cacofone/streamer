//! UPnP device descriptions: what a device says about itself after it has been discovered.
//!
//! SSDP ([`crate::ssdp`]) only tells us that a device exists and where its description is. The
//! description is an XML document with the device's name, icons and services, and the URLs
//! needed to browse or control it. A single document can describe several devices (a box with
//! an embedded media server and renderer), so the result is a tree: see
//! [`DeviceDescription`].
//!
//! [`DescriptionClient`] fetches a description with limits on size, time and parallelism and
//! checks the location first (see [`url`]). [`http`] is the small HTTP client underneath, which
//! later steps (control, events) reuse. [`parse_description`] is pure and works on bytes. Everything in a document comes from the
//! network and is treated as hostile: sizes and nesting are bounded, strings are cleaned, and
//! URLs are resolved by [`url::resolve`], which keeps every URL on the host of the location (see the
//! module docs of [`url`] for the policy).

pub(crate) mod attempt;
pub mod control;
pub mod error;
pub mod fetch;
pub mod http;
pub mod local;
pub mod parse;
pub mod state;
pub mod types;
pub mod url;
pub(crate) mod wait;

pub use control::{AudioInfo, PlaybackStatus};
pub use control::{
    AvTransport, ConnectionManager, ControlError, RenderingControl, StreamMeta, VolumeChange,
};
pub use error::DescriptionError;
pub use fetch::{DescriptionClient, FetchConfig};
pub use local::{LocalAnswer, LocalControl};
pub use parse::parse_description;
pub use state::TransportState;
pub use types::{DeviceDescription, Service, ServiceKind};
pub use types::{DeviceNode, Icon};
pub use url::is_local_address;
