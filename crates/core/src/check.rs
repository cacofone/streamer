//! Checking stations: look at the real stream of each one and work out what to record about
//! it. Used by the command line (`streamer check`) and by the terminal UI.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::playlist::Station;
use crate::stream::probe::{Container, ProbeOptions, StreamInfo, probe};
use crate::stream::{StreamClient, StreamError};

/// How to check.
#[derive(Debug, Clone, Copy)]
pub struct CheckOptions {
    /// Listen to each stream for this long to measure its bitrate; `None` only reads the start.
    pub measure: Option<Duration>,
    /// How many streams are checked at the same time (at least 1).
    pub jobs: usize,
}

impl Default for CheckOptions {
    fn default() -> CheckOptions {
        CheckOptions {
            measure: Some(Duration::from_secs(7)),
            jobs: 6,
        }
    }
}

/// The outcome for one station.
#[derive(Debug)]
pub struct Checked {
    /// The station's 1-based number in its playlist.
    pub number: usize,
    /// The station as it was when it was checked.
    pub station: Station,
    /// What the stream is, or why it could not be read.
    pub result: Result<StreamInfo, StreamError>,
}

impl Checked {
    /// The playlist attributes to record for this outcome. See [`attributes`].
    pub fn attributes(&self, date: &str) -> Vec<(String, String)> {
        attributes(&self.station, &self.result, date)
    }
}

/// Checks stations, a few at a time, and returns the outcomes in the order of their numbers.
/// `progress` is called with (done, total) after each one. Fails only when the client cannot
/// be set up; a station that cannot be read is an outcome with an error.
pub async fn check_stations(
    stations: Vec<(usize, Station)>,
    options: &CheckOptions,
    mut progress: impl FnMut(usize, usize),
) -> Result<Vec<Checked>, StreamError> {
    let client = StreamClient::new()?;
    let probe_options = ProbeOptions {
        measure: options.measure,
        timeout: options.measure.unwrap_or_default() + Duration::from_secs(15),
    };
    let total = stations.len();
    let permits = Arc::new(Semaphore::new(options.jobs.max(1)));
    let mut tasks = JoinSet::new();
    for (number, station) in stations {
        let (client, permits) = (client.clone(), Arc::clone(&permits));
        tasks.spawn(async move {
            let _permit = permits.acquire().await;
            let result = probe(&client, &station.url, &probe_options).await;
            Checked {
                number,
                station,
                result,
            }
        });
    }
    let mut checked = Vec::new();
    while let Some(done) = tasks.join_next().await {
        if let Ok(done) = done {
            checked.push(done);
            progress(checked.len(), total);
        }
    }
    checked.sort_by_key(|c| c.number);
    Ok(checked)
}

/// `44100` as `44.1`, `96000` as `96`.
pub fn format_rate(hz: u32) -> String {
    let text = format!("{:.2}", f64::from(hz) / 1000.0);
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// `24-bit/96 kHz`, or `96 kHz` when the depth is not known; empty when nothing is known.
pub fn quality(info: &StreamInfo) -> String {
    match (info.bits_per_sample, info.sample_rate) {
        (Some(bits), Some(rate)) => format!("{bits}-bit/{} kHz", format_rate(rate)),
        (None, Some(rate)) => format!("{} kHz", format_rate(rate)),
        _ => String::new(),
    }
}

/// The new `tvg-desc`: `24-bit/96 kHz | ~2620 kbps`. Only for streams whose format is known
/// from the header (FLAC). The format is exact, because it comes from the header. The bitrate
/// of a lossless stream changes with the music, and a few seconds of listening do not give a
/// good figure, so the one the playlist already has is kept; the measured one is only used
/// when the playlist has none.
pub fn new_description(info: &StreamInfo, old: Option<&str>) -> Option<String> {
    if info.bits_per_sample.is_none() || info.sample_rate.is_none() {
        return None;
    }
    let old_rate = old
        .and_then(|d| d.split_once('|'))
        .map(|(_, rate)| rate.trim().to_string())
        .filter(|r| !r.is_empty());
    let rate = old_rate.or_else(|| info.bitrate_kbps.map(|kbps| format!("~{kbps} kbps")));
    Some(match rate {
        Some(rate) => format!("{} | {rate}", quality(info)),
        None => quality(info),
    })
}

/// A short reason for a failed check, as written in the playlist (`x-status`).
pub fn describe(error: &StreamError) -> String {
    match error {
        StreamError::Status(code) => format!("refused (HTTP {code})"),
        StreamError::Timeout => "timed out".to_string(),
        StreamError::Connect(_) => "unreachable".to_string(),
        other => other.to_string(),
    }
}

/// What a check of one station found, as a line: `Jazz FM: 24-bit/96 kHz, Ogg FLAC, song
/// information: yes (Thompson Twins – Hold Me Now)`.
pub fn summary(checked: &Checked) -> String {
    let name = &checked.station.name;
    match &checked.result {
        Err(error) => format!("{name}: {}", describe(error)),
        Ok(info) => {
            let mut parts = Vec::new();
            let quality = quality(info);
            if !quality.is_empty() {
                parts.push(quality);
            }
            parts.push(info.container.label().to_string());
            match info.names_songs() {
                Some(true) => {
                    let song = info
                        .track
                        .as_ref()
                        .and_then(crate::stream::TrackInfo::headline)
                        .unwrap_or_default();
                    parts.push(format!("song information: yes ({song})"));
                }
                Some(false) => parts.push("song information: none".to_string()),
                // a kind of stream that is not looked at
                None => parts.push("song information: not checked for this kind".to_string()),
            }
            format!("{name}: {}", parts.join(", "))
        }
    }
}

/// The playlist attributes to record for one station: the exact format in `tvg-desc` (FLAC
/// only), `x-container`, `x-status` (`ok` or why not) and `x-checked`. A stream that could not
/// be read only gets the status and the date: what was known stays.
pub fn attributes(
    station: &Station,
    result: &Result<StreamInfo, StreamError>,
    date: &str,
) -> Vec<(String, String)> {
    let mut attributes = Vec::new();
    match result {
        Ok(info) => {
            if let Some(description) = new_description(info, station.description.as_deref()) {
                attributes.push(("tvg-desc".to_string(), description));
            }
            if info.container != Container::Unknown {
                attributes.push((
                    "x-container".to_string(),
                    info.container.label().to_string(),
                ));
            }
            // whether the stream names its songs, for the kinds of stream that are looked at
            if let Some(names) = info.names_songs() {
                attributes.push((
                    "x-track-info".to_string(),
                    if names { "yes" } else { "no" }.to_string(),
                ));
            }
            attributes.push(("x-status".to_string(), "ok".to_string()));
        }
        Err(error) => attributes.push(("x-status".to_string(), describe(error))),
    }
    attributes.push(("x-checked".to_string(), date.to_string()));
    attributes
}

/// Puts attributes written by [`attributes`] into a station, so that what is shown matches what
/// is saved.
pub fn apply(station: &mut Station, attributes: &[(String, String)]) {
    for (key, value) in attributes {
        let value = Some(value.clone());
        match key.as_str() {
            "tvg-desc" => station.description = value,
            "x-container" => station.container = value,
            "x-status" => station.status = value,
            "x-track-info" => station.track_info = value,
            "x-checked" => station.checked = value,
            _ => {}
        }
    }
}

/// Today's date as `2026-12-04` (UTC).
pub fn today() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    date_of_day(i64::try_from(seconds / 86_400).unwrap_or(0))
}

/// The date of a day counted from 1970-01-01.
pub fn date_of_day(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// The playlist attributes to record for every outcome, by stream URL, for
/// [`playlist::update_file`](crate::playlist::update_file) and [`apply`].
pub fn updates(checked: &[Checked], date: &str) -> Vec<(String, Vec<(String, String)>)> {
    checked
        .iter()
        .map(|c| (c.station.url.clone(), c.attributes(date)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(bits: Option<u8>, rate: Option<u32>, kbps: Option<u32>) -> StreamInfo {
        StreamInfo {
            url: "http://example.org/s".into(),
            container: Container::OggFlac,
            content_type: None,
            sample_rate: rate,
            channels: Some(2),
            bits_per_sample: bits,
            bitrate_kbps: kbps,
            track: None,
        }
    }

    #[test]
    fn rates_are_written_like_in_the_playlist() {
        assert_eq!(format_rate(44_100), "44.1");
        assert_eq!(format_rate(48_000), "48");
        assert_eq!(format_rate(96_000), "96");
        assert_eq!(format_rate(192_000), "192");
        assert_eq!(format_rate(176_400), "176.4");
        assert_eq!(format_rate(22_050), "22.05");
    }

    #[test]
    fn the_description_has_the_exact_format_and_keeps_the_old_bitrate() {
        let flac = info(Some(24), Some(96_000), Some(2620));
        // nothing in the playlist yet: the measured bitrate is used
        assert_eq!(
            new_description(&flac, None).unwrap(),
            "24-bit/96 kHz | ~2620 kbps"
        );
        // the playlist has one: it stays, only the format is corrected
        assert_eq!(
            new_description(&flac, Some("24-bit/44.1 kHz | ~1510 kbps")).unwrap(),
            "24-bit/96 kHz | ~1510 kbps"
        );
        let unmeasured = info(Some(16), Some(44_100), None);
        assert_eq!(
            new_description(&unmeasured, Some("24-bit/192 kHz | ~3700 kbps")).unwrap(),
            "16-bit/44.1 kHz | ~3700 kbps"
        );
        assert_eq!(
            new_description(&unmeasured, None).unwrap(),
            "16-bit/44.1 kHz"
        );
        // MP3 and the like: the header says no depth, so the description is left alone
        assert_eq!(
            new_description(&info(None, None, Some(128)), Some("x")),
            None
        );
    }

    #[test]
    fn dates() {
        assert_eq!(date_of_day(0), "1970-01-01");
        assert_eq!(date_of_day(20_426), "2025-12-04");
        assert_eq!(date_of_day(11_016), "2000-02-29");
        assert_eq!(today().len(), 10);
    }

    #[test]
    fn a_failed_check_only_records_the_status_and_date() {
        let station = Station::default();
        assert_eq!(
            attributes(&station, &Err(StreamError::Status(403)), "2026-12-04"),
            [
                ("x-status".to_string(), "refused (HTTP 403)".to_string()),
                ("x-checked".to_string(), "2026-12-04".to_string())
            ]
        );
    }

    fn named(headline_artist: Option<&str>, title: Option<&str>) -> StreamInfo {
        let mut stream = info(Some(16), Some(44_100), None);
        stream.track = Some(crate::stream::TrackInfo {
            artist: headline_artist.map(str::to_string),
            title: title.map(str::to_string),
            ..Default::default()
        });
        stream
    }

    #[test]
    fn a_stream_that_names_its_songs_is_recorded_as_such() {
        let station = Station::default();
        let attributes = |stream: StreamInfo| attributes(&station, &Ok(stream), "2026-12-04");
        let value = |attributes: &[(String, String)]| {
            attributes
                .iter()
                .find(|(key, _)| key == "x-track-info")
                .map(|(_, value)| value.clone())
        };
        // an artist, or a title, or both: it names its songs
        assert_eq!(
            value(&attributes(named(Some("A"), Some("B")))).as_deref(),
            Some("yes")
        );
        assert_eq!(
            value(&attributes(named(None, Some("Artist - Song")))).as_deref(),
            Some("yes")
        );
        assert_eq!(
            value(&attributes(named(Some("A"), None))).as_deref(),
            Some("yes")
        );
        // nothing, or only what says nothing: it does not
        assert_eq!(value(&attributes(named(None, None))).as_deref(), Some("no"));
        let mut quiet = info(Some(16), Some(44_100), None);
        quiet.track = None;
        assert_eq!(value(&attributes(quiet)).as_deref(), Some("no"));
    }

    #[test]
    fn a_kind_of_stream_that_is_not_looked_at_says_nothing_about_songs() {
        let mut mp3 = info(None, None, Some(128));
        mp3.container = Container::Mp3;
        let attributes = attributes(&Station::default(), &Ok(mp3), "2026-12-04");
        assert!(attributes.iter().all(|(key, _)| key != "x-track-info"));
    }

    #[test]
    fn a_failed_check_keeps_what_was_known_about_songs() {
        let station = Station {
            track_info: Some("yes".to_string()),
            ..Station::default()
        };
        let attributes = attributes(&station, &Err(StreamError::Status(403)), "2026-12-04");
        assert!(attributes.iter().all(|(key, _)| key != "x-track-info"));
        let mut changed = station.clone();
        apply(&mut changed, &attributes);
        assert_eq!(changed.track_info.as_deref(), Some("yes"));
    }

    #[test]
    fn the_answer_is_applied_to_the_station() {
        let mut station = Station::default();
        apply(
            &mut station,
            &[("x-track-info".to_string(), "no".to_string())],
        );
        assert_eq!(station.track_info.as_deref(), Some("no"));
    }

    #[test]
    fn attributes_are_applied_to_a_station() {
        let mut station = Station {
            description: Some("16-bit/44.1 kHz | ~900 kbps".into()),
            ..Station::default()
        };
        let result = Ok(info(Some(24), Some(48_000), None));
        let attributes = attributes(&station, &result, "2026-12-04");
        apply(&mut station, &attributes);
        assert_eq!(
            station.description.as_deref(),
            Some("24-bit/48 kHz | ~900 kbps")
        );
        assert_eq!(station.container.as_deref(), Some("Ogg FLAC"));
        assert_eq!(station.status.as_deref(), Some("ok"));
        assert_eq!(station.checked.as_deref(), Some("2026-12-04"));
    }
}
