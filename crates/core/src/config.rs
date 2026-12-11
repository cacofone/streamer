//! The user's configuration file.
//!
//! It is a TOML file in the place where each system keeps the settings of a user:
//!
//! | System | File |
//! |---|---|
//! | Linux and other Unix | `$XDG_CONFIG_HOME/cacofone/streamer/config.toml`, or `~/.config/cacofone/streamer/config.toml` |
//! | macOS | `~/Library/Application Support/cacofone/streamer/config.toml` |
//! | Windows | `%APPDATA%\cacofone\streamer\config.toml` |
//!
//! It holds the renderer that was used last, so that the next start can find it again without
//! searching the network (see [`crate::renderer::fetch_renderer`]), and the station that was
//! started last, which the terminal UI starts again:
//!
//! ```toml
//! [renderer]
//! name = "Living Room"
//! uuid = "0a1b2c3d-..."
//! location = "http://192.168.0.9:60006/upnp/desc/aios_device/aios_device.xml"
//!
//! [station]
//! name = "Example Radio Main Mix"
//! url = "https://stream.example.com/flac"
//! ```
//!
//! The program also writes what it finds out about a renderer, so that the next start does not
//! have to find it out again: the best format that is sent to it (`rate` and `bits`). Delete
//! them to find it out again. What a person chose for the speaker is kept there too: `playback`
//! is `relay` (the default) or `direct`, and `quality_rate` with `quality_bits` fix the format
//! that is sent, which is then never lowered (without them the quality is Auto):
//!
//! ```toml
//! [formats."ac691ba0-54f7-4f60-8693-4655f9c95309"]
//! rate = 48000
//! bits = 16
//! playback = "direct"
//! quality_rate = 96000
//! quality_bits = 24
//! ```
//!
//! A missing file is an empty configuration. A file that cannot be read as TOML is an error, and
//! it is never overwritten: it is the user's file, which may hold more than this program writes.
//! Keys that this program does not know are kept when it saves.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The most that is read from a configuration file; a real one is a few hundred bytes.
const MAX_SIZE: u64 = 64 * 1024;

/// The family of systems whose conventions decide where the file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Os {
    /// Linux and the other Unix systems.
    Unix,
    /// macOS.
    Mac,
    /// Windows.
    Windows,
}

impl Os {
    /// The system this program runs on.
    pub(crate) fn current() -> Os {
        if cfg!(target_os = "macos") {
            Os::Mac
        } else if cfg!(windows) {
            Os::Windows
        } else {
            Os::Unix
        }
    }
}

/// Where the configuration file is on `os`, given the environment. `None` when the place cannot
/// be told (no home directory).
pub(crate) fn config_path_for(os: Os, env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let set = |name: &str| env(name).filter(|value| !value.trim().is_empty());
    let base = match os {
        Os::Unix => match set("XDG_CONFIG_HOME") {
            // the specification says a relative path is to be ignored (a path that starts with
            // a slash is absolute here, whatever system this runs on)
            Some(dir) if dir.starts_with('/') => PathBuf::from(dir),
            _ => PathBuf::from(set("HOME")?).join(".config"),
        },
        Os::Mac => PathBuf::from(set("HOME")?)
            .join("Library")
            .join("Application Support"),
        Os::Windows => PathBuf::from(set("APPDATA")?),
    };
    Some(base.join("cacofone").join("streamer").join("config.toml"))
}

/// Where the configuration file is on this system.
pub fn default_config_path() -> Option<PathBuf> {
    config_path_for(Os::current(), &|name| std::env::var(name).ok())
}

/// The renderer that was used last.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedRenderer {
    /// Its name, for showing while it is being found.
    pub name: String,
    /// Its uuid: what says that it is the same device.
    pub uuid: String,
    /// The address of its device description.
    pub location: String,
}

/// What the station that was started last was doing when the program was left.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SavedState {
    /// It was playing: it plays again at the next start.
    #[default]
    Playing,
    /// It was paused: it is selected at the next start and waits for the resume key.
    Paused,
    /// It was stopped: it is selected at the next start and not played.
    Stopped,
}

/// The station that was started last.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedStation {
    /// Its name, for reading the file.
    pub name: String,
    /// Its address in the playlist: what says which station it is.
    pub url: String,
    /// What it was doing. A file without it (written by an earlier version) means playing.
    #[serde(default)]
    pub state: SavedState,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// What a renderer was found to take: the best format that is sent to it; and what a person
/// chose for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SavedFormat {
    /// Samples per second at most; no limit is known when it is missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<u32>,
    /// Bits per sample at most.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bits: Option<u16>,
    /// Relay (the default) or direct.
    #[serde(default, skip_serializing_if = "is_default")]
    pub playback: crate::formats::Playback,
    /// The fixed format's samples per second; with `quality_bits`. Missing is Auto.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality_rate: Option<u32>,
    /// The fixed format's bits per sample.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality_bits: Option<u16>,
}

impl SavedFormat {
    /// What the memory is told at the start.
    pub(crate) fn cap(&self) -> Option<crate::stream::pcm::OutputFormat> {
        match (self.rate, self.bits) {
            (Some(rate), Some(bits)) => Some(crate::stream::pcm::OutputFormat { rate, bits }),
            _ => None,
        }
    }

    /// The choices.
    pub(crate) fn settings(&self) -> crate::formats::SpeakerSettings {
        let quality = match (self.quality_rate, self.quality_bits) {
            (Some(rate), Some(bits)) => {
                crate::formats::Quality::Fixed(crate::stream::pcm::OutputFormat { rate, bits })
            }
            _ => crate::formats::Quality::Auto,
        };
        crate::formats::SpeakerSettings {
            playback: self.playback,
            quality,
        }
    }

    /// What is written for a renderer.
    pub(crate) fn of(
        cap: Option<crate::stream::pcm::OutputFormat>,
        settings: crate::formats::SpeakerSettings,
    ) -> SavedFormat {
        let fixed = match settings.quality {
            crate::formats::Quality::Fixed(format) => Some(format),
            crate::formats::Quality::Auto => None,
        };
        SavedFormat {
            rate: cap.map(|f| f.rate),
            bits: cap.map(|f| f.bits),
            playback: settings.playback,
            quality_rate: fixed.map(|f| f.rate),
            quality_bits: fixed.map(|f| f.bits),
        }
    }
}

/// What the configuration file says.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// What each renderer (by its uuid) was found to play at most, as `[formats.<uuid>]`.
    pub formats: std::collections::BTreeMap<String, SavedFormat>,
    /// The renderer that was used last.
    pub renderer: Option<SavedRenderer>,
    /// The station that was started last.
    pub station: Option<SavedStation>,
}

/// Why the configuration could not be read or written.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The file could not be read or written.
    #[error("{path}: {message}")]
    Io {
        /// The file.
        path: String,
        /// What went wrong.
        message: String,
    },
    /// The file is not valid TOML, or not what this program expects.
    #[error("{path}: {message}")]
    Invalid {
        /// The file.
        path: String,
        /// What is wrong with it.
        message: String,
    },
}

fn io_error(path: &Path, error: &std::io::Error) -> ConfigError {
    ConfigError::Io {
        path: path.display().to_string(),
        message: error.to_string(),
    }
}

fn invalid(path: &Path, message: impl ToString) -> ConfigError {
    ConfigError::Invalid {
        path: path.display().to_string(),
        message: message.to_string(),
    }
}

/// The text of the file, or `None` when there is none.
fn read_text(path: &Path) -> Result<Option<String>, ConfigError> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(path, &error)),
    };
    let mut text = String::new();
    std::io::Read::read_to_string(&mut std::io::Read::take(file, MAX_SIZE + 1), &mut text)
        .map_err(|e| io_error(path, &e))?;
    if text.len() as u64 > MAX_SIZE {
        return Err(invalid(path, "the file is too large"));
    }
    Ok(Some(text))
}

impl Config {
    /// Reads the configuration at `path`. A file that does not exist gives an empty one.
    pub fn load(path: &Path) -> Result<Config, ConfigError> {
        match read_text(path)? {
            None => Ok(Config::default()),
            Some(text) => toml::from_str(&text).map_err(|e| invalid(path, e)),
        }
    }
}

/// Writes `renderer` as the renderer that was used last, keeping everything else that the file
/// holds. The folders are made when they are not there, the file is replaced in one step so that
/// a crash never leaves half of it, and a file that cannot be read is an error and is left as it
/// is.
pub(crate) fn save_renderer(path: &Path, renderer: &SavedRenderer) -> Result<(), ConfigError> {
    save_entry(path, "renderer", renderer)
}

/// Writes `station` as the station that was started last, in the same way as
/// [`save_renderer`]: everything else that the file holds is kept.
pub(crate) fn save_station(path: &Path, station: &SavedStation) -> Result<(), ConfigError> {
    save_entry(path, "station", station)
}

/// Writes one table of the file (`key`), keeping everything else that the file holds. The
/// folders are made when they are not there. The file is replaced in one step, so that a crash
/// never leaves half of it. A file that cannot be read is an error and is left as it is.
fn save_entry<T: Serialize>(path: &Path, key: &str, entry: &T) -> Result<(), ConfigError> {
    write_table(
        path,
        |table, value| {
            table.insert(key.to_string(), value);
        },
        entry,
    )
}

/// Writes what a renderer was found to play at most, as `[formats.<uuid>]`, keeping everything
/// else that the file holds, in the same way as [`save_renderer`].
pub(crate) fn save_format(
    path: &Path,
    uuid: &str,
    format: &SavedFormat,
) -> Result<(), ConfigError> {
    write_table(
        path,
        |table, value| {
            let formats = table
                .entry("formats".to_string())
                .or_insert_with(|| toml::Value::Table(toml::Table::new()));
            // a "formats" that is not a table is the user's: it is replaced only by a table
            if !formats.is_table() {
                *formats = toml::Value::Table(toml::Table::new());
            }
            if let Some(formats) = formats.as_table_mut() {
                formats.insert(uuid.to_string(), value);
            }
        },
        format,
    )
}

/// Reads the file, lets `put` add `entry` (as a value) to its table, and writes it back.
fn write_table<T: Serialize>(
    path: &Path,
    put: impl FnOnce(&mut toml::Table, toml::Value),
    entry: &T,
) -> Result<(), ConfigError> {
    let mut table = match read_text(path)? {
        None => toml::Table::new(),
        Some(text) => text.parse::<toml::Table>().map_err(|e| invalid(path, e))?,
    };
    let value = toml::Value::try_from(entry).map_err(|e| invalid(path, e))?;
    put(&mut table, value);
    let body = toml::to_string_pretty(&table).map_err(|e| invalid(path, e))?;
    let text = format!(
        "# Cacofone Streamer. The renderer and the station that were used last are kept here, so\n\
         # that the next start finds the renderer without a search and plays the station again.\n\
         # Delete a table to forget it.\n\n{body}"
    );

    if let Some(folder) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(folder).map_err(|e| io_error(path, &e))?;
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(".{}.tmp", std::process::id()));
    let temporary = PathBuf::from(temporary);
    std::fs::write(&temporary, text).map_err(|e| io_error(path, &e))?;
    std::fs::rename(&temporary, path).map_err(|e| {
        let _ = std::fs::remove_file(&temporary);
        io_error(path, &e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_string())
        }
    }

    fn tail() -> PathBuf {
        Path::new("cacofone").join("streamer").join("config.toml")
    }

    #[test]
    fn on_unix_the_xdg_folder_is_used_when_it_is_set() {
        let path = config_path_for(
            Os::Unix,
            &env(&[("XDG_CONFIG_HOME", "/home/a/cfg"), ("HOME", "/home/a")]),
        );
        assert_eq!(path, Some(Path::new("/home/a/cfg").join(tail())));
    }

    #[test]
    fn on_unix_the_dot_config_folder_is_the_default() {
        let path = config_path_for(Os::Unix, &env(&[("HOME", "/home/a")]));
        assert_eq!(path, Some(Path::new("/home/a/.config").join(tail())));
        // an empty or relative XDG_CONFIG_HOME is not used (as the specification says)
        for xdg in ["", "  ", "relative/dir"] {
            let path = config_path_for(
                Os::Unix,
                &env(&[("XDG_CONFIG_HOME", xdg), ("HOME", "/home/a")]),
            );
            assert_eq!(
                path,
                Some(Path::new("/home/a/.config").join(tail())),
                "{xdg:?}"
            );
        }
    }

    #[test]
    fn on_macos_it_is_in_application_support() {
        let path = config_path_for(Os::Mac, &env(&[("HOME", "/Users/a")]));
        assert_eq!(
            path,
            Some(Path::new("/Users/a/Library/Application Support").join(tail()))
        );
    }

    #[test]
    fn on_windows_it_is_in_appdata() {
        let path = config_path_for(
            Os::Windows,
            &env(&[("APPDATA", r"C:\Users\a\AppData\Roaming")]),
        );
        assert_eq!(
            path,
            Some(PathBuf::from(r"C:\Users\a\AppData\Roaming").join(tail()))
        );
    }

    #[test]
    fn without_a_home_there_is_no_place() {
        assert_eq!(config_path_for(Os::Unix, &env(&[])), None);
        assert_eq!(config_path_for(Os::Mac, &env(&[("HOME", "")])), None);
        assert_eq!(config_path_for(Os::Windows, &env(&[("HOME", "/x")])), None);
    }

    /// A folder of its own for a test, removed at the end.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let dir = std::env::temp_dir().join(format!(
                "cacofone-config-{name}-{}-{nanos}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn living_room() -> SavedRenderer {
        SavedRenderer {
            name: "Living Room".to_string(),
            uuid: "0a1b2c3d-0000-1111-2222-333344445555".to_string(),
            location: "http://192.168.0.9:60006/desc.xml".to_string(),
        }
    }

    #[test]
    fn what_a_renderer_plays_is_saved_per_renderer_and_keeps_the_rest_of_the_file() {
        let dir = Scratch::new("formats");
        let path = dir.0.join("config.toml");
        save_renderer(&path, &living_room()).unwrap();
        let tv = SavedFormat {
            rate: Some(48_000),
            bits: Some(16),
            playback: crate::formats::Playback::Direct,
            ..SavedFormat::default()
        };
        let hifi = SavedFormat {
            rate: Some(96_000),
            bits: Some(24),
            quality_rate: Some(96_000),
            quality_bits: Some(24),
            ..SavedFormat::default()
        };
        save_format(&path, "tv-uuid", &tv).unwrap();
        save_format(&path, "amp-uuid", &hifi).unwrap();
        // saving a renderer's format again replaces it
        save_format(&path, "tv-uuid", &tv).unwrap();
        let config = Config::load(&path).unwrap();
        assert_eq!(config.renderer, Some(living_room()));
        assert_eq!(config.formats.len(), 2);
        assert_eq!(config.formats["tv-uuid"], tv);
        assert_eq!(config.formats["amp-uuid"], hifi);
        let text = std::fs::read_to_string(&path).unwrap();
        // what is the usual is not written
        assert_eq!(text.matches("playback").count(), 1, "{text}");
        assert_eq!(text.matches("quality_rate").count(), 1, "{text}");
    }

    #[test]
    fn a_missing_file_is_an_empty_configuration() {
        let dir = Scratch::new("missing");
        assert_eq!(
            Config::load(&dir.0.join("none.toml")).unwrap(),
            Config::default()
        );
    }

    #[test]
    fn a_saved_renderer_is_read_again() {
        let dir = Scratch::new("roundtrip");
        // the folders are made on the way
        let path = dir.0.join("a").join("b").join("config.toml");
        save_renderer(&path, &living_room()).unwrap();
        let config = Config::load(&path).unwrap();
        assert_eq!(config.renderer, Some(living_room()));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[renderer]"), "{text}");
        assert!(text.contains("name = \"Living Room\""), "{text}");
        // no half-written file is left beside it
        let others: Vec<_> = std::fs::read_dir(path.parent().unwrap()).unwrap().collect();
        assert_eq!(others.len(), 1);
    }

    #[test]
    fn saving_again_replaces_the_renderer_and_keeps_what_else_is_in_the_file() {
        let dir = Scratch::new("keeps");
        let path = dir.0.join("config.toml");
        std::fs::write(
            &path,
            "theme = \"dark\"\n\n[renderer]\nname = \"Old\"\nuuid = \"x\"\nlocation = \"http://10.0.0.1/\"\n\n[other]\nkey = 1\n",
        )
        .unwrap();
        save_renderer(&path, &living_room()).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("theme = \"dark\""), "{text}");
        assert!(text.contains("[other]"), "{text}");
        assert!(!text.contains("Old"), "{text}");
        assert_eq!(Config::load(&path).unwrap().renderer, Some(living_room()));
    }

    fn jazz() -> SavedStation {
        SavedStation {
            name: "Jazz FM".to_string(),
            url: "https://example.org/jazz.flac".to_string(),
            state: SavedState::Playing,
        }
    }

    #[test]
    fn the_state_of_the_station_is_kept_and_an_old_file_means_playing() {
        let dir = Scratch::new("state");
        let path = dir.0.join("config.toml");
        let paused = SavedStation {
            state: SavedState::Paused,
            ..jazz()
        };
        save_station(&path, &paused).unwrap();
        assert_eq!(Config::load(&path).unwrap().station, Some(paused));
        std::fs::write(
            &path,
            "[station]\nname = \"Jazz FM\"\nurl = \"https://example.org/jazz.flac\"\n",
        )
        .unwrap();
        assert_eq!(Config::load(&path).unwrap().station, Some(jazz()));
    }

    #[test]
    fn the_renderer_and_the_station_are_kept_side_by_side() {
        let dir = Scratch::new("both");
        let path = dir.0.join("config.toml");
        save_renderer(&path, &living_room()).unwrap();
        save_station(&path, &jazz()).unwrap();
        let config = Config::load(&path).unwrap();
        assert_eq!(config.renderer, Some(living_room()));
        assert_eq!(config.station, Some(jazz()));
        // and another station replaces the first, with the renderer still there
        let rock = SavedStation {
            name: "Rock FM".to_string(),
            url: "https://example.org/rock.flac".to_string(),
            state: SavedState::Playing,
        };
        save_station(&path, &rock).unwrap();
        let config = Config::load(&path).unwrap();
        assert_eq!(config.station, Some(rock));
        assert_eq!(config.renderer, Some(living_room()));
    }

    #[test]
    fn a_file_that_is_not_toml_is_an_error_and_is_not_overwritten() {
        let dir = Scratch::new("broken");
        let path = dir.0.join("config.toml");
        std::fs::write(&path, "this is [not toml").unwrap();
        assert!(matches!(
            Config::load(&path),
            Err(ConfigError::Invalid { .. })
        ));
        assert!(matches!(
            save_renderer(&path, &living_room()),
            Err(ConfigError::Invalid { .. })
        ));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "this is [not toml");
    }

    #[test]
    fn a_renderer_with_a_missing_key_is_an_error_not_a_guess() {
        let dir = Scratch::new("partial");
        let path = dir.0.join("config.toml");
        std::fs::write(&path, "[renderer]\nname = \"x\"\n").unwrap();
        assert!(matches!(
            Config::load(&path),
            Err(ConfigError::Invalid { .. })
        ));
    }

    #[test]
    fn unknown_keys_are_ignored_when_reading() {
        let dir = Scratch::new("unknown");
        let path = dir.0.join("config.toml");
        std::fs::write(&path, "volume = 3\n").unwrap();
        assert_eq!(Config::load(&path).unwrap(), Config::default());
    }

    #[test]
    fn a_huge_file_is_refused() {
        let dir = Scratch::new("huge");
        let path = dir.0.join("config.toml");
        std::fs::write(&path, "#".repeat(70 * 1024)).unwrap();
        assert!(matches!(
            Config::load(&path),
            Err(ConfigError::Invalid { .. })
        ));
    }
}
