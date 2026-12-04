//! The `check` command: look at the real stream of every station and report (and, if asked,
//! record in the playlist) what it is and how good it is.

use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

use clap::Args;
use serde::Serialize;
use streamer_core::playlist::{self, MAX_PLAYLIST_BYTES, Station};
use streamer_core::stream::probe::{Container, ProbeOptions, StreamInfo, probe};
use streamer_core::stream::{StreamClient, StreamError};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::discover::CliError;
use crate::play::{PlaylistArgs, fail};

#[derive(Debug, Clone, Args)]
pub struct CheckArgs {
    #[command(flatten)]
    pub playlist: PlaylistArgs,

    /// Only check this station: its number, or its name (or part of it)
    pub station: Option<String>,

    /// Write what was found into the playlist: the quality in the description, and the
    /// container, status and date as attributes
    #[arg(long)]
    pub update: bool,

    /// How long to listen to each stream to measure its bitrate, in seconds (the first 1.5
    /// are not counted)
    #[arg(long, default_value_t = 7, value_parser = clap::value_parser!(u64).range(0..=60))]
    pub measure: u64,

    /// How many streams are checked at the same time
    #[arg(long, default_value_t = 6, value_parser = clap::value_parser!(u64).range(1..=32))]
    pub jobs: u64,

    /// Print one JSON object per station instead of a table
    #[arg(long)]
    pub json: bool,
}

/// The outcome for one station.
struct Checked {
    number: usize,
    station: Station,
    result: Result<StreamInfo, StreamError>,
}

#[derive(Serialize)]
struct Line<'a> {
    number: usize,
    name: &'a str,
    url: &'a str,
    status: String,
    container: Option<&'static str>,
    bits_per_sample: Option<u8>,
    sample_rate: Option<u32>,
    channels: Option<u8>,
    bitrate_kbps: Option<u32>,
    content_type: Option<&'a str>,
    playlist_says: Option<&'a str>,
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
fn new_description(info: &StreamInfo, old: Option<&str>) -> Option<String> {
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

fn describe(error: &StreamError) -> String {
    match error {
        StreamError::Status(code) => format!("refused (HTTP {code})"),
        StreamError::Timeout => "timed out".to_string(),
        StreamError::Connect(_) => "unreachable".to_string(),
        other => other.to_string(),
    }
}

pub async fn run<O: Write, E: Write>(
    args: &CheckArgs,
    out: &mut O,
    err: &mut E,
) -> Result<(), CliError> {
    let path = &args.playlist.playlist;
    let size = std::fs::metadata(path)
        .map_err(|e| fail(format!("cannot read {}: {e}", path.display())))?
        .len();
    if size > MAX_PLAYLIST_BYTES as u64 {
        return Err(fail(format!("{} is too large", path.display())));
    }
    let text = std::fs::read_to_string(path)
        .map_err(|e| fail(format!("cannot read {}: {e}", path.display())))?;
    let stations =
        playlist::parse_m3u(&text).map_err(|e| fail(format!("{}: {e}", path.display())))?;

    let selected: Vec<(usize, Station)> = match &args.station {
        Some(query) => {
            let found = playlist::find_station(&stations, query)
                .ok_or_else(|| fail(format!("no single station matches \"{query}\"")))?;
            let number = stations
                .iter()
                .position(|s| s.url == found.url)
                .unwrap_or(0)
                + 1;
            vec![(number, found.clone())]
        }
        None => stations
            .iter()
            .cloned()
            .enumerate()
            .map(|(i, s)| (i + 1, s))
            .collect(),
    };
    if !args.json {
        writeln!(
            err,
            "Checking {} stream(s), listening to each for {} seconds...",
            selected.len(),
            args.measure
        )?;
    }

    let client = StreamClient::new().map_err(|e| fail(format!("cannot start: {e}")))?;
    let options = ProbeOptions {
        measure: (args.measure > 0).then(|| Duration::from_secs(args.measure)),
        timeout: Duration::from_secs(args.measure + 15),
    };
    let permits = Arc::new(Semaphore::new(usize::try_from(args.jobs).unwrap_or(6)));
    let mut tasks = JoinSet::new();
    for (number, station) in selected {
        let (client, permits) = (client.clone(), Arc::clone(&permits));
        tasks.spawn(async move {
            let _permit = permits.acquire().await;
            let result = probe(&client, &station.url, &options).await;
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
        }
    }
    checked.sort_by_key(|c| c.number);

    if args.json {
        for c in &checked {
            let info = c.result.as_ref().ok();
            let line = Line {
                number: c.number,
                name: &c.station.name,
                url: &c.station.url,
                status: match &c.result {
                    Ok(_) => "ok".to_string(),
                    Err(e) => describe(e),
                },
                container: info.map(|i| i.container.label()),
                bits_per_sample: info.and_then(|i| i.bits_per_sample),
                sample_rate: info.and_then(|i| i.sample_rate),
                channels: info.and_then(|i| i.channels),
                bitrate_kbps: info.and_then(|i| i.bitrate_kbps),
                content_type: info.and_then(|i| i.content_type.as_deref()),
                playlist_says: c.station.description.as_deref(),
            };
            writeln!(out, "{}", serde_json::to_string(&line).unwrap_or_default())?;
        }
    } else {
        table(&checked, out)?;
    }

    if args.update {
        let date = today();
        let updates: std::collections::HashMap<&str, Vec<(String, String)>> = checked
            .iter()
            .map(|c| (c.station.url.as_str(), attributes(c, &date)))
            .collect();
        let new_text = playlist::update_playlist(&text, |url| updates.get(url).cloned());
        if new_text == text {
            writeln!(err, "The playlist is already up to date.")?;
        } else {
            write_atomically(path, &new_text)
                .map_err(|e| fail(format!("cannot write {}: {e}", path.display())))?;
            writeln!(err, "Updated {}.", path.display())?;
        }
    } else if !args.json {
        writeln!(
            err,
            "Nothing was written. Run again with --update to record this in the playlist."
        )?;
    }
    Ok(())
}

/// The attributes to write for one station.
fn attributes(c: &Checked, date: &str) -> Vec<(String, String)> {
    let mut attributes = Vec::new();
    match &c.result {
        Ok(info) => {
            if let Some(description) = new_description(info, c.station.description.as_deref()) {
                attributes.push(("tvg-desc".to_string(), description));
            }
            if info.container != Container::Unknown {
                attributes.push((
                    "x-container".to_string(),
                    info.container.label().to_string(),
                ));
            }
            attributes.push(("x-status".to_string(), "ok".to_string()));
        }
        Err(error) => attributes.push(("x-status".to_string(), describe(error))),
    }
    attributes.push(("x-checked".to_string(), date.to_string()));
    attributes
}

fn table<O: Write>(checked: &[Checked], out: &mut O) -> Result<(), CliError> {
    let mut rows: Vec<[String; 6]> = vec![[
        "#".into(),
        "NAME".into(),
        "CONTAINER".into(),
        "QUALITY".into(),
        "KBPS".into(),
        "RESULT".into(),
    ]];
    for c in checked {
        let name: String = c.station.name.chars().take(34).collect();
        let row = match &c.result {
            Ok(info) => {
                let quality = quality(info);
                let old = c
                    .station
                    .description
                    .as_deref()
                    .and_then(|d| d.split('|').next())
                    .map(str::trim)
                    .unwrap_or("");
                let result = if old.is_empty() || quality.is_empty() || old == quality {
                    "ok".to_string()
                } else {
                    format!("differs (playlist: {old})")
                };
                [
                    c.number.to_string(),
                    name,
                    info.container.label().to_string(),
                    if quality.is_empty() {
                        "-".into()
                    } else {
                        quality
                    },
                    info.bitrate_kbps.map_or("-".into(), |k| k.to_string()),
                    result,
                ]
            }
            Err(error) => [
                c.number.to_string(),
                name,
                "-".into(),
                "-".into(),
                "-".into(),
                describe(error),
            ],
        };
        rows.push(row);
    }
    let widths: Vec<usize> = (0..5)
        .map(|i| rows.iter().map(|r| r[i].chars().count()).max().unwrap_or(0))
        .collect();
    for row in &rows {
        let mut line = String::new();
        for (i, cell) in row.iter().enumerate() {
            line.push_str(cell);
            if let Some(width) = widths.get(i) {
                line.push_str(&" ".repeat(width.saturating_sub(cell.chars().count()) + 2));
            }
        }
        writeln!(out, "{}", line.trim_end())?;
    }
    Ok(())
}

/// Today's date as `2026-12-04` (UTC).
fn today() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    date_of_day(i64::try_from(seconds / 86_400).unwrap_or(0))
}

/// The date of a day counted from 1970-01-01.
fn date_of_day(days: i64) -> String {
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

/// Writes to a temporary file next to the target and renames it, so that a failure cannot
/// leave a half-written playlist.
fn write_atomically(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = std::path::PathBuf::from(temporary);
    std::fs::write(&temporary, text)?;
    std::fs::rename(&temporary, path)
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
    fn the_description_has_the_measured_bitrate_or_keeps_the_old_one() {
        let flac = info(Some(24), Some(96_000), Some(2620));
        assert_eq!(
            new_description(&flac, None).unwrap(),
            "24-bit/96 kHz | ~2620 kbps"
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
    }

    #[test]
    fn a_failed_check_only_records_the_status_and_date() {
        let c = Checked {
            number: 1,
            station: Station::default(),
            result: Err(StreamError::Status(403)),
        };
        assert_eq!(
            attributes(&c, "2026-12-04"),
            [
                ("x-status".to_string(), "refused (HTTP 403)".to_string()),
                ("x-checked".to_string(), "2026-12-04".to_string())
            ]
        );
    }
}
