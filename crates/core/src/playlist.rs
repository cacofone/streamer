//! Station playlists in the extended M3U format (`#EXTM3U` / `#EXTINF`).
//!
//! A playlist is a plain text file chosen by the user, but it is still parsed defensively:
//! the size, the number of stations and the length of every field are bounded, and only
//! `http` and `https` stream URLs are kept.

use std::path::{Path, PathBuf};

use serde::Serialize;
use url::Url;

/// Largest playlist accepted.
pub(crate) const MAX_PLAYLIST_BYTES: usize = 1024 * 1024;
/// Most stations read from one playlist; later ones are ignored.
pub(crate) const MAX_STATIONS: usize = 2000;
const MAX_FIELD_CHARS: usize = 300;

/// What a station says about its audio, from its description: `24-bit/192 kHz | ~5580 kbps`.
///
/// The playlist keeps this as one piece of text. It is read here, once, and nowhere else: the
/// format on the left of the bar and the bit rate on the right, each as text (to show) and as a
/// number (to sort and compare), when it is there.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Quality {
    format: String,
    bitrate: String,
    bits: Option<u32>,
    rate: Option<u32>,
    kbps: Option<u32>,
}

impl Quality {
    /// Reads a description. Anything is accepted: what is not understood is kept as text and has
    /// no number.
    pub fn parse(description: &str) -> Quality {
        let (format, bitrate) = match description.split_once('|') {
            Some((format, bitrate)) => (format.trim(), bitrate.trim()),
            None => (description.trim(), ""),
        };
        let (bits, rate) = format.split_once('/').unwrap_or((format, ""));
        let bits = bits
            .trim()
            .strip_suffix("-bit")
            .and_then(|n| n.trim().parse().ok());
        let rate = rate
            .trim()
            .strip_suffix("kHz")
            .and_then(|n| n.trim().parse::<f64>().ok())
            .map(|khz| (khz * 1000.0).round() as u32);
        let kbps = bitrate
            .trim_start_matches('~')
            .strip_suffix("kbps")
            .and_then(|n| n.trim().parse().ok());
        Quality {
            format: format.to_string(),
            bitrate: bitrate.to_string(),
            bits,
            rate,
            kbps,
        }
    }

    /// The format as it is written: `24-bit/192 kHz`.
    pub fn format(&self) -> &str {
        &self.format
    }

    /// The bit rate as it is written: `~5580 kbps`. Empty when the description has none.
    pub fn bitrate(&self) -> &str {
        &self.bitrate
    }

    /// The bit depth, when the format says it.
    pub fn bits(&self) -> Option<u32> {
        self.bits
    }

    /// The sample rate in Hz, when the format says it.
    pub fn rate(&self) -> Option<u32> {
        self.rate
    }

    /// The bit rate in kilobits per second (`~5580 kbps`), when the description says it.
    pub fn kbps(&self) -> Option<u32> {
        self.kbps
    }

    /// Whether there is nothing to show.
    pub fn is_empty(&self) -> bool {
        self.format.is_empty() && self.bitrate.is_empty()
    }

    /// Whether the stream is better than CD quality: more than 16 bits, or more than 48 kHz.
    pub fn is_hi_res(&self) -> bool {
        self.bits.is_some_and(|bits| bits > 16) || self.rate.is_some_and(|hz| hz > 48_000)
    }
}

/// The description as it is written: `24-bit/192 kHz | ~5580 kbps`, or just the format when
/// there is no bit rate.
impl std::fmt::Display for Quality {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.bitrate.is_empty() {
            f.write_str(&self.format)
        } else {
            write!(f, "{} | {}", self.format, self.bitrate)
        }
    }
}

/// One radio station.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Station {
    /// The name to show; never empty (falls back to the host of the stream).
    pub name: String,
    /// The stream URL (`http` or `https`).
    pub url: String,
    /// The logo URL from `tvg-logo`, if any.
    pub logo: Option<String>,
    /// The description from `tvg-desc` (for example the audio quality), if any.
    pub description: Option<String>,
    /// What the stream is, from `x-container` (`Ogg FLAC`, `FLAC`, `MP3`, ...), if it was checked.
    pub container: Option<String>,
    /// How the last check went, from `x-status` (`ok`, `unreachable`, ...), if it was checked.
    pub status: Option<String>,
    /// Whether the stream names its songs (an artist or a title), from `x-track-info`: `yes` or
    /// `no`. Unknown when the stream was not checked, or is a kind that is not looked at.
    pub track_info: Option<String>,
    /// The date of the last check (`2026-12-04`), from `x-checked`.
    pub checked: Option<String>,
    /// Whether the playlist recommends this station (`x-featured="yes"`): it is shown on top.
    pub featured: bool,
    /// What kinds of music it plays, from `x-tags` (`Rock,Retro`): only the names of `TYPES`
    /// count, in their own spelling.
    pub tags: Vec<&'static str>,
}

/// The types a station can have, in the order they are listed.
pub(crate) const TYPES: [&str; 11] = [
    "Rock",
    "Pop",
    "Classical",
    "Jazz",
    "Electronic",
    "Retro",
    "World",
    "Chill",
    "Urban",
    "Eclectic",
    "Talk",
];

/// The types in a list of names (`rock, Retro`), whatever the case, each once; names that are
/// not types are left out.
pub(crate) fn parse_types(names: &str) -> Vec<&'static str> {
    TYPES
        .into_iter()
        .filter(|kind| {
            names
                .split(',')
                .any(|name| name.trim().eq_ignore_ascii_case(kind))
        })
        .collect()
}

/// How many of the stations have each type, for the types that have any.
pub fn type_counts(stations: &[Station]) -> Vec<(&'static str, usize)> {
    TYPES
        .into_iter()
        .map(|kind| {
            (
                kind,
                stations.iter().filter(|s| s.tags.contains(&kind)).count(),
            )
        })
        .filter(|(_, count)| *count > 0)
        .collect()
}

/// Keeps the indices of the stations that have at least one of the `types` (a list of names, as
/// in `parse_types`); an empty list keeps them all.
pub fn of_types(stations: &[Station], indices: Vec<usize>, types: &str) -> Vec<usize> {
    let wanted = parse_types(types);
    if wanted.is_empty() {
        return indices;
    }
    indices
        .into_iter()
        .filter(|&i| stations[i].tags.iter().any(|kind| wanted.contains(kind)))
        .collect()
}

/// Why a playlist could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlaylistError {
    /// The text is larger than `MAX_PLAYLIST_BYTES`.
    #[error("the playlist is too large")]
    TooLarge,
    /// The text has no station with a usable stream URL.
    #[error("the playlist has no stations")]
    NoStations,
}

/// Why a playlist file could not be read or written. The messages name the file.
#[derive(Debug, thiserror::Error)]
pub enum PlaylistFileError {
    /// The file could not be read.
    #[error("cannot read {}: {source}", path.display())]
    Read {
        /// The file.
        path: PathBuf,
        /// Why.
        source: std::io::Error,
    },
    /// The file is larger than `MAX_PLAYLIST_BYTES`.
    #[error("{} is too large", path.display())]
    TooLarge {
        /// The file.
        path: PathBuf,
    },
    /// The text of the file is not a usable playlist.
    #[error("{}: {source}", path.display())]
    Parse {
        /// The file.
        path: PathBuf,
        /// Why.
        source: PlaylistError,
    },
    /// The file could not be written.
    #[error("cannot write {}: {source}", path.display())]
    Write {
        /// The file.
        path: PathBuf,
        /// Why.
        source: std::io::Error,
    },
}

/// Reads the text of a playlist file, refusing one larger than [`MAX_PLAYLIST_BYTES`] before
/// reading it.
pub(crate) fn read_file(path: &Path) -> Result<String, PlaylistFileError> {
    let read_error = |source| PlaylistFileError::Read {
        path: path.to_path_buf(),
        source,
    };
    let size = std::fs::metadata(path).map_err(read_error)?.len();
    if size > MAX_PLAYLIST_BYTES as u64 {
        return Err(PlaylistFileError::TooLarge {
            path: path.to_path_buf(),
        });
    }
    std::fs::read_to_string(path).map_err(read_error)
}

/// Reads the stations of a playlist file.
pub fn load(path: &Path) -> Result<Vec<Station>, PlaylistFileError> {
    parse_m3u(&read_file(path)?).map_err(|source| PlaylistFileError::Parse {
        path: path.to_path_buf(),
        source,
    })
}

/// Changes the attributes of stations in a playlist file: `changes` holds, for a stream URL, the
/// attributes to set (see `update_playlist`). The file is read again first, so that changes
/// made to it meanwhile are kept, and it is only written when its text changes, atomically.
/// Returns whether it was written.
pub fn update_file(
    path: &Path,
    changes: &[(String, Vec<(String, String)>)],
) -> Result<bool, PlaylistFileError> {
    let text = read_file(path)?;
    let new_text = update_playlist(&text, |url| {
        changes
            .iter()
            .find(|(u, _)| u == url)
            .map(|(_, attributes)| attributes.clone())
    });
    if new_text == text {
        return Ok(false);
    }
    write_atomically(path, &new_text).map_err(|source| PlaylistFileError::Write {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(true)
}

/// Writes to a temporary file next to the target and renames it, so that a failure cannot
/// leave a half-written playlist.
pub(crate) fn write_atomically(path: &Path, text: &str) -> std::io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    std::fs::write(&temporary, text)?;
    std::fs::rename(&temporary, path)
}

/// The station of the playlist that a renderer is playing, given the address it reports. The
/// address is compared as a URL, so a renderer that writes it a little differently (a trailing
/// slash on a bare host, the case of the host) still names the station.
pub fn find_by_url<'a>(stations: &'a [Station], reported: &str) -> Option<&'a Station> {
    stations.iter().find(|s| same_address(&s.url, reported))
}

/// The indices of the stations whose name contains `filter`, whatever its case, in the order of
/// the playlist. An empty filter lets every station through.
pub fn matching(stations: &[Station], filter: &str) -> Vec<usize> {
    let filter = filter.to_lowercase();
    stations
        .iter()
        .enumerate()
        .filter(|(_, s)| filter.is_empty() || s.name.to_lowercase().contains(&filter))
        .map(|(i, _)| i)
        .collect()
}

/// What the list of stations can be ordered by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortBy {
    /// The name, alphabetically.
    Name,
    /// Whether the stream names its songs.
    Songs,
    /// The kind of stream (`FLAC`, `Ogg FLAC`, ...), alphabetically.
    Format,
    /// The audio quality: the bit depth first, then the sample rate.
    Quality,
    /// The bit rate.
    Bitrate,
}

impl SortBy {
    /// The column that a short name stands for (`name`, `songs`, `format`, `quality`, `bitrate`).
    pub fn parse(name: &str) -> Option<SortBy> {
        Some(match name {
            "name" => SortBy::Name,
            "songs" => SortBy::Songs,
            "format" => SortBy::Format,
            "quality" => SortBy::Quality,
            "bitrate" => SortBy::Bitrate,
            _ => return None,
        })
    }
}

/// Puts these indices of `stations` in order. A station that has nothing to compare (no
/// bit rate, say) always comes last, whichever way the order goes; stations that compare equal
/// stay in the order of the playlist.
pub fn sorted(
    stations: &[Station],
    mut indices: Vec<usize>,
    by: SortBy,
    descending: bool,
) -> Vec<usize> {
    // one kind of key for every column: a number, then a text; none when there is nothing to compare
    let key = |i: usize| -> Option<(u64, String)> {
        let station = &stations[i];
        match by {
            SortBy::Name => Some((0, station.name.to_lowercase())),
            SortBy::Songs => Some((
                u64::from(station.track_info.as_deref() == Some("yes")),
                String::new(),
            )),
            SortBy::Format => station.container.as_ref().map(|c| (0, c.to_lowercase())),
            SortBy::Quality => {
                let quality = station.quality();
                quality.bits().map(|bits| {
                    (
                        u64::from(bits) * 1_000_000 + quality.rate().map_or(0, u64::from),
                        String::new(),
                    )
                })
            }
            SortBy::Bitrate => station.kbps().map(|kbps| (u64::from(kbps), String::new())),
        }
    };
    indices.sort_by(|&a, &b| {
        let (x, y) = (key(a), key(b));
        let order = match (x, y) {
            (None, None) => std::cmp::Ordering::Equal,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (Some(_), None) => std::cmp::Ordering::Less,
            (Some(x), Some(y)) if descending => y.cmp(&x),
            (Some(x), Some(y)) => x.cmp(&y),
        };
        order.then(a.cmp(&b))
    });
    indices
}

/// The index of the station to feature: the first one the playlist recommends (`x-featured`), or
/// else the one with the highest bit rate.
pub fn featured(stations: &[Station]) -> Option<usize> {
    if let Some(recommended) = stations.iter().position(|s| s.featured) {
        return Some(recommended);
    }
    stations
        .iter()
        .enumerate()
        .filter_map(|(i, s)| s.kbps().map(|kbps| (i, kbps)))
        // the first one wins a tie
        .min_by_key(|&(i, kbps)| (std::cmp::Reverse(kbps), i))
        .map(|(i, _)| i)
}

impl Station {
    /// What the description says about the audio.
    pub fn quality(&self) -> Quality {
        Quality::parse(self.description.as_deref().unwrap_or(""))
    }

    /// The bit depth of the stream, from the description.
    pub fn bit_depth(&self) -> Option<u32> {
        self.quality().bits()
    }

    /// The sample rate in Hz, from the description.
    pub fn sample_rate(&self) -> Option<u32> {
        self.quality().rate()
    }

    /// The bit rate in kilobits per second, from the description (`~5580 kbps`).
    pub fn kbps(&self) -> Option<u32> {
        self.quality().kbps()
    }

    /// Whether the stream is better than CD quality: more than 16 bits, or more than 48 kHz.
    pub fn is_hi_res(&self) -> bool {
        self.quality().is_hi_res()
    }
}

/// Whether two stream addresses are the same, ignoring how they are written (a trailing slash on
/// a bare host, the case of the host).
pub(crate) fn same_address(a: &str, b: &str) -> bool {
    a == b
        || matches!(
            (Url::parse(a), Url::parse(b)),
            (Ok(a), Ok(b)) if a == b
        )
}

/// Reads the stations of an M3U playlist. Lines that are not understood are skipped.
pub(crate) fn parse_m3u(text: &str) -> Result<Vec<Station>, PlaylistError> {
    if text.len() > MAX_PLAYLIST_BYTES {
        return Err(PlaylistError::TooLarge);
    }
    let mut stations = Vec::new();
    let mut pending: Option<ExtInf> = None;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.is_empty() || line.eq_ignore_ascii_case("#EXTM3U") {
            continue;
        }
        if let Some(info) = line.strip_prefix("#EXTINF:") {
            pending = Some(parse_extinf(info));
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let info = pending.take();
        let Some(url) = clean_url(line) else { continue };
        let info = info.unwrap_or_default();
        let name = if info.title.is_empty() {
            Url::parse(&url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_string))
                .unwrap_or_else(|| url.clone())
        } else {
            info.title
        };
        stations.push(Station {
            name,
            url,
            logo: info.logo.and_then(|l| clean_url(&l)),
            description: info.description,
            container: info.container,
            status: info.status,
            track_info: info.track_info,
            checked: info.checked,
            featured: info.featured.as_deref() == Some("yes"),
            tags: parse_types(info.tags.as_deref().unwrap_or("")),
        });
        if stations.len() >= MAX_STATIONS {
            break;
        }
    }
    if stations.is_empty() {
        Err(PlaylistError::NoStations)
    } else {
        Ok(stations)
    }
}

/// Sets attributes on an `#EXTINF` line, keeping everything else on it: an attribute that is
/// there gets the new value, others are added after the last attribute. Quotes and control
/// characters in values are removed. A line that is not an `#EXTINF` line is returned as it is.
pub(crate) fn set_attributes(line: &str, attributes: &[(&str, &str)]) -> String {
    let Some(info) = line.strip_prefix("#EXTINF:") else {
        return line.to_string();
    };
    let (mut attrs, title) = match split_at_title(info) {
        Some(i) => (info[..i].to_string(), info[i..].to_string()),
        None => (info.to_string(), String::new()),
    };
    for (key, value) in attributes {
        let value: String = value
            .chars()
            .filter(|c| !c.is_control())
            .map(|c| if c == '"' { '\'' } else { c })
            .collect();
        let marker = format!("{key}=\"");
        // an attribute name must start a word, so `desc=` does not match inside `tvg-desc=`
        let found = attrs
            .match_indices(&marker)
            .find(|(at, _)| *at == 0 || attrs[..*at].ends_with(' '))
            .map(|(at, _)| at);
        match found {
            Some(at) => {
                let value_start = at + marker.len();
                if let Some(length) = attrs[value_start..].find('"') {
                    attrs.replace_range(value_start..value_start + length, &value);
                }
            }
            None => attrs.push_str(&format!(" {key}=\"{value}\"")),
        }
    }
    format!("#EXTINF:{attrs}{title}")
}

/// Rewrites a playlist, changing the attributes of the stations for which `changes` returns
/// some (it is asked with the stream URL). Everything else is kept exactly as it was: other
/// lines, comments, line endings.
pub(crate) fn update_playlist(
    text: &str,
    mut changes: impl FnMut(&str) -> Option<Vec<(String, String)>>,
) -> String {
    let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
    let mut extinf: Option<usize> = None;
    for index in 0..lines.len() {
        let trimmed = lines[index].trim();
        if trimmed.starts_with("#EXTINF:") {
            extinf = Some(index);
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some(previous) = extinf.take() else {
            continue;
        };
        let Some(url) = clean_url(trimmed) else {
            continue;
        };
        let Some(attributes) = changes(&url) else {
            continue;
        };
        let line = &lines[previous];
        let content = line.trim_end_matches(['\r', '\n']);
        let ending = &line[content.len()..];
        let pairs: Vec<(&str, &str)> = attributes
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        lines[previous] = format!("{}{ending}", set_attributes(content, &pairs));
    }
    lines.concat()
}

/// Finds a station by 1-based number, exact name or part of the name (ignoring case).
/// A part of a name that fits several stations picks none.
pub fn find_station<'a>(stations: &'a [Station], query: &str) -> Option<&'a Station> {
    let query = query.trim();
    if let Ok(number) = query.parse::<usize>() {
        return number.checked_sub(1).and_then(|i| stations.get(i));
    }
    let lower = query.to_lowercase();
    if let Some(exact) = stations.iter().find(|s| s.name.to_lowercase() == lower) {
        return Some(exact);
    }
    let mut partial = stations
        .iter()
        .filter(|s| s.name.to_lowercase().contains(&lower));
    match (partial.next(), partial.next()) {
        (Some(only), None) => Some(only),
        _ => None,
    }
}

/// What an `#EXTINF` line says.
#[derive(Debug, Default)]
struct ExtInf {
    title: String,
    logo: Option<String>,
    description: Option<String>,
    container: Option<String>,
    status: Option<String>,
    track_info: Option<String>,
    checked: Option<String>,
    featured: Option<String>,
    tags: Option<String>,
}

/// Where the attributes of an `#EXTINF` line end and the title begins: the first comma that is
/// not inside quotes.
fn split_at_title(info: &str) -> Option<usize> {
    let mut in_quotes = false;
    for (i, c) in info.char_indices() {
        match c {
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => return Some(i),
            _ => {}
        }
    }
    None
}

/// `info` is what follows `#EXTINF:`: `-1 key="value" ...,Title`.
fn parse_extinf(info: &str) -> ExtInf {
    let (attrs, title) = match split_at_title(info) {
        Some(i) => (&info[..i], &info[i + 1..]),
        None => (info, ""),
    };
    ExtInf {
        title: limit(title.trim()),
        logo: attribute(attrs, "tvg-logo"),
        description: attribute(attrs, "tvg-desc"),
        container: attribute(attrs, "x-container"),
        status: attribute(attrs, "x-status"),
        track_info: attribute(attrs, "x-track-info"),
        checked: attribute(attrs, "x-checked"),
        featured: attribute(attrs, "x-featured"),
        tags: attribute(attrs, "x-tags"),
    }
}

fn attribute(attrs: &str, name: &str) -> Option<String> {
    let marker = format!("{name}=\"");
    let start = attrs.find(&marker)? + marker.len();
    let end = attrs[start..].find('"')?;
    let value = limit(attrs[start..start + end].trim());
    (!value.is_empty()).then_some(value)
}

fn limit(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(MAX_FIELD_CHARS)
        .collect()
}

fn clean_url(text: &str) -> Option<String> {
    let url = Url::parse(text.trim()).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "#EXTM3U\n\
#EXTINF:-1 tvg-logo=\"https://example.org/a.jpg\" tvg-desc=\"24-bit/192 kHz | ~5580 kbps\",Radio One | Trance\n\
https://stream.example.org:8052/trance.flac\n\
#EXTINF:-1,Jazz, Live\n\
http://10.0.0.1:8000/jazz\n\
#EXTINF:-1,Bad\n\
file:///etc/passwd\n\
ftp://example.org/x\n\
http://example.org/noinfo\n";

    fn station_of(name: &str, container: &str, description: &str) -> Station {
        Station {
            name: name.to_string(),
            url: format!("http://example.org/{name}"),
            container: Some(container.to_string()),
            description: Some(description.to_string()),
            ..Station::default()
        }
    }

    #[test]
    fn a_description_is_read_into_its_format_and_bit_rate() {
        let q = Quality::parse("24-bit/192 kHz | ~5580 kbps");
        assert_eq!((q.format(), q.bitrate()), ("24-bit/192 kHz", "~5580 kbps"));
        assert_eq!(
            (q.bits(), q.rate(), q.kbps()),
            (Some(24), Some(192_000), Some(5580))
        );
        assert_eq!(q.to_string(), "24-bit/192 kHz | ~5580 kbps");
        // no bit rate: only the format
        let bare = Quality::parse("16-bit/44.1 kHz");
        assert_eq!(
            (bare.rate(), bare.kbps(), bare.bitrate()),
            (Some(44_100), None, "")
        );
        assert_eq!(bare.to_string(), "16-bit/44.1 kHz");
        // what is not understood is kept as text, without a number
        let odd = Quality::parse(" FLAC ");
        assert_eq!((odd.format(), odd.bits(), odd.rate()), ("FLAC", None, None));
        assert!(Quality::parse("").is_empty());
        assert!(!odd.is_empty());
    }

    #[test]
    fn the_quality_is_read_from_the_description() {
        let s = station_of("A", "Ogg FLAC", "24-bit/192 kHz | ~5580 kbps");
        assert_eq!((s.bit_depth(), s.kbps()), (Some(24), Some(5580)));
        assert_eq!(s.sample_rate(), Some(192_000));
        assert_eq!(
            station_of("B", "FLAC", "16-bit/44.1 kHz | ~900 kbps").sample_rate(),
            Some(44_100)
        );
        assert!(s.is_hi_res());
        let cd = station_of("B", "FLAC", "16-bit/44.1 kHz | ~900 kbps");
        assert!(!cd.is_hi_res());
        // 16 bits, but above 48 kHz
        assert!(station_of("C", "FLAC", "16-bit/96 kHz | ~1800 kbps").is_hi_res());
        let bare = Station::default();
        assert_eq!(
            (bare.bit_depth(), bare.kbps(), bare.is_hi_res()),
            (None, None, false)
        );
    }

    #[test]
    fn the_station_with_the_highest_rate_is_featured() {
        let stations = vec![
            station_of("Rock", "FLAC", "16-bit/44.1 kHz | ~900 kbps"),
            station_of("Jazz", "Ogg FLAC", "24-bit/192 kHz | ~5580 kbps"),
            station_of("Pop", "Ogg FLAC", "24-bit/192 kHz | ~5580 kbps"),
        ];
        assert_eq!(featured(&stations), Some(1));
        assert_eq!(featured(&[Station::default()]), None);
    }

    #[test]
    fn a_station_the_playlist_recommends_is_featured_before_the_highest_rate() {
        let text = "#EXTM3U\n#EXTINF:-1 tvg-desc=\"24-bit/192 kHz | ~5580 kbps\",Fast\nhttp://example.org/a\n#EXTINF:-1 x-featured=\"yes\" tvg-desc=\"16-bit/44.1 kHz | ~900 kbps\",Chosen\nhttp://example.org/b\n";
        let stations = parse_m3u(text).unwrap();
        assert_eq!(featured(&stations), Some(1));
    }

    #[test]
    fn the_stations_are_ordered_by_a_column_with_the_ones_without_a_value_last() {
        let mut jazz = station_of("Jazz", "Ogg FLAC", "24-bit/96 kHz | ~2620 kbps");
        jazz.track_info = Some("yes".to_string());
        let rock = station_of("rock", "FLAC", "16-bit/44.1 kHz | ~900 kbps");
        let pop = station_of("Pop", "Ogg FLAC", "24-bit/192 kHz | ~5580 kbps");
        let bare = Station {
            name: "Bare".to_string(),
            url: "http://example.org/bare".to_string(),
            ..Station::default()
        };
        let stations = vec![jazz, rock, pop, bare];
        let all = || vec![0, 1, 2, 3];
        // names, whatever their case
        assert_eq!(sorted(&stations, all(), SortBy::Name, false), [3, 0, 2, 1]);
        assert_eq!(sorted(&stations, all(), SortBy::Name, true), [1, 2, 0, 3]);
        // the best quality first or last, and the station with none always last
        assert_eq!(
            sorted(&stations, all(), SortBy::Quality, false),
            [1, 0, 2, 3]
        );
        assert_eq!(
            sorted(&stations, all(), SortBy::Quality, true),
            [2, 0, 1, 3]
        );
        assert_eq!(
            sorted(&stations, all(), SortBy::Bitrate, true),
            [2, 0, 1, 3]
        );
        // kinds of stream: the ones that are the same stay in the order of the playlist
        assert_eq!(
            sorted(&stations, all(), SortBy::Format, false),
            [1, 0, 2, 3]
        );
        // song titles: those that have them first when descending
        assert_eq!(sorted(&stations, all(), SortBy::Songs, true), [0, 1, 2, 3]);
        // only the indices that are given are ordered
        assert_eq!(
            sorted(&stations, vec![2, 1], SortBy::Bitrate, false),
            [1, 2]
        );
    }

    #[test]
    fn a_column_is_named_by_a_short_word() {
        assert_eq!(SortBy::parse("quality"), Some(SortBy::Quality));
        assert_eq!(SortBy::parse("nonsense"), None);
    }

    #[test]
    fn a_filter_matches_part_of_a_name_whatever_its_case() {
        let stations = parse_m3u(SAMPLE).unwrap();
        assert_eq!(matching(&stations, ""), [0, 1, 2]);
        assert_eq!(matching(&stations, "jAZ"), [1]);
        assert!(matching(&stations, "rock").is_empty());
    }

    #[test]
    fn reads_names_attributes_and_urls() {
        let stations = parse_m3u(SAMPLE).unwrap();
        assert_eq!(stations.len(), 3);
        assert_eq!(stations[0].name, "Radio One | Trance");
        assert_eq!(
            stations[0].logo.as_deref(),
            Some("https://example.org/a.jpg")
        );
        assert_eq!(
            stations[0].description.as_deref(),
            Some("24-bit/192 kHz | ~5580 kbps")
        );
        assert_eq!(stations[1].name, "Jazz, Live");
        assert_eq!(stations[2].name, "example.org");
    }

    #[test]
    fn only_http_streams_are_kept() {
        let stations = parse_m3u(SAMPLE).unwrap();
        assert!(stations.iter().all(|s| s.url.starts_with("http")));
    }

    #[test]
    fn empty_or_huge_input_is_an_error() {
        assert_eq!(parse_m3u("#EXTM3U\n"), Err(PlaylistError::NoStations));
        let huge = "x".repeat(MAX_PLAYLIST_BYTES + 1);
        assert_eq!(parse_m3u(&huge), Err(PlaylistError::TooLarge));
    }

    #[test]
    fn finds_by_number_name_and_part() {
        let stations = parse_m3u(SAMPLE).unwrap();
        assert_eq!(find_station(&stations, "2").unwrap().name, "Jazz, Live");
        assert_eq!(find_station(&stations, "0"), None);
        assert_eq!(find_station(&stations, "9"), None);
        assert_eq!(
            find_station(&stations, "jazz, live").unwrap().url,
            stations[1].url
        );
        assert_eq!(
            find_station(&stations, "trance").unwrap().name,
            "Radio One | Trance"
        );
        assert_eq!(
            find_station(&stations, "o"),
            None,
            "ambiguous part picks none"
        );
    }

    #[test]
    fn whether_a_stream_names_its_songs_is_read() {
        let text = "#EXTM3U\n#EXTINF:-1 x-track-info=\"yes\",A\nhttp://example.org/a\n#EXTINF:-1 x-track-info=\"no\",B\nhttp://example.org/b\n#EXTINF:-1,C\nhttp://example.org/c\n";
        let stations = parse_m3u(text).unwrap();
        assert_eq!(stations[0].track_info.as_deref(), Some("yes"));
        assert_eq!(stations[1].track_info.as_deref(), Some("no"));
        assert_eq!(stations[2].track_info, None, "not checked: not known");
    }

    #[test]
    fn extra_attributes_are_read() {
        let text = "#EXTM3U\n#EXTINF:-1 tvg-desc=\"24-bit/96 kHz | ~2620 kbps\" x-container=\"Ogg FLAC\" x-status=\"ok\" x-checked=\"2026-12-04\",Jazz\nhttp://example.org/j\n";
        let station = &parse_m3u(text).unwrap()[0];
        assert_eq!(station.container.as_deref(), Some("Ogg FLAC"));
        assert_eq!(station.status.as_deref(), Some("ok"));
        assert_eq!(station.checked.as_deref(), Some("2026-12-04"));
        assert_eq!(station.name, "Jazz");
    }

    #[test]
    fn attributes_are_replaced_and_added_without_touching_the_rest() {
        let line = "#EXTINF:-1 tvg-logo=\"https://e.org/a.jpg\" tvg-desc=\"old\",Radio, One";
        let new = set_attributes(
            line,
            &[
                ("tvg-desc", "24-bit/96 kHz | ~2620 kbps"),
                ("x-container", "Ogg FLAC"),
            ],
        );
        assert_eq!(
            new,
            "#EXTINF:-1 tvg-logo=\"https://e.org/a.jpg\" tvg-desc=\"24-bit/96 kHz | ~2620 kbps\" x-container=\"Ogg FLAC\",Radio, One"
        );
        // a name that is only part of another does not match
        let line = "#EXTINF:-1 tvg-desc=\"a\",T";
        assert_eq!(
            set_attributes(line, &[("desc", "b")]),
            "#EXTINF:-1 tvg-desc=\"a\" desc=\"b\",T"
        );
        // quotes in a value cannot break the line
        assert_eq!(
            set_attributes("#EXTINF:-1,T", &[("x", "a\"b")]),
            "#EXTINF:-1 x=\"a'b\",T"
        );
        assert_eq!(set_attributes("# comment", &[("x", "y")]), "# comment");
    }

    #[test]
    fn a_playlist_is_rewritten_only_where_asked() {
        let text = "#EXTM3U\r\n# my comment\r\n#EXTINF:-1 tvg-desc=\"old\",A\r\nhttp://example.org/a\r\n#EXTINF:-1,B\r\nhttp://example.org/b\r\n";
        let out = update_playlist(text, |url| {
            url.ends_with("/a")
                .then(|| vec![("tvg-desc".to_string(), "new".to_string())])
        });
        assert_eq!(
            out,
            "#EXTM3U\r\n# my comment\r\n#EXTINF:-1 tvg-desc=\"new\",A\r\nhttp://example.org/a\r\n#EXTINF:-1,B\r\nhttp://example.org/b\r\n"
        );
        // nothing to change: byte for byte the same
        assert_eq!(update_playlist(text, |_| None), text);
    }

    #[test]
    fn the_bundled_playlist_parses() {
        let text = include_str!("../../../stations/cacofone-hifi-radio.m3u");
        let stations = parse_m3u(text).unwrap();
        assert!(stations.len() > 50);
    }

    fn named(name: &str, url: &str) -> Station {
        Station {
            name: name.to_string(),
            url: url.to_string(),
            ..Station::default()
        }
    }

    #[test]
    fn a_station_is_found_by_the_address_the_renderer_reports() {
        let stations = [
            named("Jazz", "http://example.org/Jazz"),
            named("Rock", "http://example.org/Rock"),
        ];
        assert_eq!(
            find_by_url(&stations, "http://example.org/Rock")
                .unwrap()
                .name,
            "Rock"
        );
        assert!(find_by_url(&stations, "http://example.org/other").is_none());
    }

    #[test]
    fn addresses_written_differently_are_the_same() {
        let stations = [named("Bare", "http://Example.ORG/")];
        // a bare host with and without the slash, and the host in another case
        assert!(find_by_url(&stations, "http://example.org").is_some());
        assert!(find_by_url(&stations, "http://EXAMPLE.org/").is_some());
        // a different path is another stream
        assert!(find_by_url(&stations, "http://example.org/x").is_none());
    }

    fn temporary_file(name: &str, text: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "streamer-core-{name}-{}-{:?}.m3u",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn a_playlist_file_is_loaded() {
        let path = temporary_file(
            "load",
            "#EXTM3U\n#EXTINF:-1,Jazz\nhttp://example.org/jazz\n",
        );
        let stations = load(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(stations.len(), 1);
        assert_eq!(stations[0].name, "Jazz");
    }

    #[test]
    fn the_errors_of_a_playlist_file_name_the_file() {
        let missing = std::env::temp_dir().join("streamer-core-no-such-playlist.m3u");
        let error = load(&missing).unwrap_err();
        assert!(matches!(error, PlaylistFileError::Read { .. }));
        assert!(error.to_string().starts_with("cannot read "));
        assert!(error.to_string().contains("no-such-playlist"));

        let empty = temporary_file("empty", "#EXTM3U\n");
        let error = load(&empty).unwrap_err();
        std::fs::remove_file(&empty).unwrap();
        assert!(matches!(error, PlaylistFileError::Parse { .. }));
        assert!(
            error
                .to_string()
                .ends_with(": the playlist has no stations")
        );

        let large = temporary_file("large", &"#".repeat(MAX_PLAYLIST_BYTES + 1));
        let error = load(&large).unwrap_err();
        std::fs::remove_file(&large).unwrap();
        assert!(matches!(error, PlaylistFileError::TooLarge { .. }));
        assert!(error.to_string().ends_with(" is too large"));
    }

    #[test]
    fn the_types_of_a_station_come_from_x_tags() {
        let text = "#EXTM3U\n#EXTINF:-1 x-tags=\"retro, Rock,nonsense\",A\nhttp://example.org/a\n#EXTINF:-1,B\nhttp://example.org/b\n#EXTINF:-1 x-tags=\"Jazz\",C\nhttp://example.org/c\n";
        let stations = parse_m3u(text).unwrap();
        assert_eq!(stations[0].tags, ["Rock", "Retro"]);
        assert!(stations[1].tags.is_empty());
        assert_eq!(
            type_counts(&stations),
            [("Rock", 1), ("Jazz", 1), ("Retro", 1)]
        );
        let all = matching(&stations, "");
        assert_eq!(of_types(&stations, all.clone(), "jazz,retro"), [0, 2]);
        assert_eq!(of_types(&stations, all.clone(), "unknown"), all);
    }

    #[test]
    fn a_file_is_updated_only_when_its_text_changes() {
        let path = temporary_file(
            "update",
            "#EXTM3U\n#EXTINF:-1,Jazz\nhttp://example.org/jazz\n",
        );
        let changes = vec![(
            "http://example.org/jazz".to_string(),
            vec![("x-status".to_string(), "ok".to_string())],
        )];
        assert!(update_file(&path, &changes).unwrap());
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains(r#"x-status="ok""#)
        );
        // the same changes again leave the file as it is
        assert!(!update_file(&path, &changes).unwrap());
        // a station that is not in the file changes nothing
        let other = vec![("http://example.org/other".to_string(), changes[0].1.clone())];
        assert!(!update_file(&path, &other).unwrap());
        std::fs::remove_file(&path).unwrap();
    }
}
