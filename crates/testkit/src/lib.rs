//! Fake UPnP devices for testing Cacofone Streamer.
//!
//! This crate is a test and simulation tool and is never published. It
//! deliberately does **not** depend on `streamer-core`: it builds everything
//! from plain strings, `tokio` and `std`, so it checks our code against the
//! real wire format independently of our own parsers and types.
//!
//! - [`xml`]: a builder for synthetic device description documents.
//! - [`presets`]: ready-made devices modeled on common product shapes.
//! - [`http`]: a hand-written HTTP/1.1 server with injectable behaviors.
//! - [`ssdp`]: SSDP packet building, matching and a responder.
//! - [`device`]: [`FakeDevice`], which combines all of the above on loopback.
//!
//! Everything is synthetic: made-up names, uuids derived from seeds, no serial
//! numbers or addresses of real devices.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod device;
pub mod http;
pub mod presets;
pub mod ssdp;
pub mod xml;

pub use device::FakeDevice;
pub use http::{HttpBehavior, RecordedRequest};
pub use presets::Preset;
pub use xml::{DescriptionBuilder, DeviceBuilder, DeviceSpec};
