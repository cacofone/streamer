//! Station playlists in the extended M3U format (`#EXTM3U` / `#EXTINF`).
//!
//! A playlist is a plain text file chosen by the user, but it is still parsed defensively:
//! the size, the number of stations and the length of every field are bounded, and only
//! `http` and `https` stream URLs are kept.

use serde::Serialize;
use url::Url;

/// Largest playlist accepted.
pub const MAX_PLAYLIST_BYTES: usize = 1024 * 1024;
/// Most stations read from one playlist; later ones are ignored.
pub const MAX_STATIONS: usize = 2000;
const MAX_FIELD_CHARS: usize = 300;

/// One radio station.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Station {
    /// The name to show; never empty (falls back to the host of the stream).
    pub name: String,
    /// The stream URL (`http` or `https`).
    pub url: String,
    /// The logo URL from `tvg-logo`, if any.
    pub logo: Option<String>,
    /// The description from `tvg-desc` (for example the audio quality), if any.
    pub description: Option<String>,
}

/// Why a playlist could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlaylistError {
    /// The text is larger than [`MAX_PLAYLIST_BYTES`].
    #[error("the playlist is too large")]
    TooLarge,
    /// The text has no station with a usable stream URL.
    #[error("the playlist has no stations")]
    NoStations,
}

/// Reads the stations of an M3U playlist. Lines that are not understood are skipped.
pub fn parse_m3u(text: &str) -> Result<Vec<Station>, PlaylistError> {
    if text.len() > MAX_PLAYLIST_BYTES {
        return Err(PlaylistError::TooLarge);
    }
    let mut stations = Vec::new();
    let mut pending: Option<(String, Option<String>, Option<String>)> = None;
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
        let (title, logo, description) = info.unwrap_or_default();
        let name = if title.is_empty() {
            Url::parse(&url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_string))
                .unwrap_or_else(|| url.clone())
        } else {
            title
        };
        stations.push(Station {
            name,
            url,
            logo: logo.and_then(|l| clean_url(&l)),
            description,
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

/// `info` is what follows `#EXTINF:`: `-1 key="value" ...,Title`.
fn parse_extinf(info: &str) -> (String, Option<String>, Option<String>) {
    let mut attrs = String::new();
    let mut title = String::new();
    let mut in_quotes = false;
    let mut rest = info.char_indices();
    let mut split = None;
    for (i, c) in rest.by_ref() {
        match c {
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => {
                split = Some(i);
                break;
            }
            _ => {}
        }
    }
    match split {
        Some(i) => {
            attrs.push_str(&info[..i]);
            title.push_str(&info[i + 1..]);
        }
        None => attrs.push_str(info),
    }
    (
        limit(title.trim()),
        attribute(&attrs, "tvg-logo"),
        attribute(&attrs, "tvg-desc"),
    )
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
    fn the_bundled_playlist_parses() {
        let text = include_str!("../../../stations/wiim-custom-stations-flac.m3u");
        let stations = parse_m3u(text).unwrap();
        assert!(stations.len() > 50);
    }
}
