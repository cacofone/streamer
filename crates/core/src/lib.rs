//! Shared core of Cacofone Streamer.
//!
//! Every front end (CLI, TUI and the native apps) talks to this crate.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod check;
pub mod config;
pub mod playlist;
pub mod renderer;
pub mod session;
pub mod ssdp;
pub mod stream;
pub mod upnp;

/// Version of the core, as set in the workspace manifest.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_not_empty() {
        assert!(!version().is_empty());
    }
}
