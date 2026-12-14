//! Shared core of Cacofone Streamer.
//!
//! Every front end (CLI, TUI, web and the native apps) talks to this crate. What a front end
//! that controls playback does is in [`player`]; the front end itself only shows it.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod budget;
pub mod check;
pub mod config;
pub mod formats;
pub mod limits;
pub mod local;
pub mod logos;
pub mod player;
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
