//! The `check` command: look at the real stream of every station and report (and, if asked,
//! record in the playlist) what it is and how good it is.

use std::io::Write;
use std::time::Duration;

use clap::Args;
use serde::Serialize;
use streamer_core::check::{self, CheckOptions, Checked, check_stations, describe, quality, today};
use streamer_core::playlist::{self, Station};

use crate::discover::CliError;
use crate::play::{PlaylistArgs, fail};

#[derive(Debug, Clone, Args)]
pub(crate) struct CheckArgs {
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
    /// Whether the stream names its songs; `null` when this kind of stream is not looked at.
    names_songs: Option<bool>,
    /// The song the stream announced when it was checked, as an example.
    song: Option<String>,
    content_type: Option<&'a str>,
    playlist_says: Option<&'a str>,
}

pub(crate) async fn run<O: Write, E: Write>(
    args: &CheckArgs,
    out: &mut O,
    err: &mut E,
) -> Result<(), CliError> {
    let path = &args.playlist.playlist;
    let stations = playlist::load(path).map_err(|e| fail(e.to_string()))?;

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

    let options = CheckOptions {
        measure: (args.measure > 0).then(|| Duration::from_secs(args.measure)),
        jobs: usize::try_from(args.jobs).unwrap_or(6),
    };
    let checked = check_stations(selected, &options, |_, _| {})
        .await
        .map_err(|e| fail(format!("cannot start: {e}")))?;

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
                names_songs: info.and_then(|i| i.names_songs()),
                song: info
                    .and_then(|i| i.track.as_ref())
                    .and_then(streamer_core::stream::TrackInfo::headline),
                content_type: info.and_then(|i| i.content_type.as_deref()),
                playlist_says: c.station.description.as_deref(),
            };
            writeln!(out, "{}", serde_json::to_string(&line).unwrap_or_default())?;
        }
    } else {
        table(&checked, out)?;
    }

    if args.update {
        let updates = check::updates(&checked, &today());
        // the file is read again, so that changes made to it meanwhile are kept
        if playlist::update_file(path, &updates).map_err(|e| fail(e.to_string()))? {
            writeln!(err, "Updated {}.", path.display())?;
        } else {
            writeln!(err, "The playlist is already up to date.")?;
        }
    } else if !args.json {
        writeln!(
            err,
            "Nothing was written. Run again with --update to record this in the playlist."
        )?;
    }
    Ok(())
}

/// Whether a stream names its songs, for the table: `yes` and the song it said, `no`, or `-` for
/// a kind of stream that is not looked at.
fn songs_text(info: &streamer_core::stream::probe::StreamInfo) -> String {
    match info.names_songs() {
        Some(true) => {
            let song = info
                .track
                .as_ref()
                .and_then(streamer_core::stream::TrackInfo::headline)
                .unwrap_or_default();
            // a short example, so that the table stays a table
            let song: String = song.chars().take(32).collect();
            format!("yes ({song})")
        }
        Some(false) => "no".to_string(),
        None => "-".to_string(),
    }
}

fn table<O: Write>(checked: &[Checked], out: &mut O) -> Result<(), CliError> {
    let mut rows: Vec<[String; 7]> = vec![[
        "#".into(),
        "NAME".into(),
        "CONTAINER".into(),
        "QUALITY".into(),
        "KBPS".into(),
        "SONGS".into(),
        "RESULT".into(),
    ]];
    for c in checked {
        let name: String = c.station.name.chars().take(34).collect();
        let row = match &c.result {
            Ok(info) => {
                let quality = quality(info);
                let old_quality = c.station.quality();
                let old = old_quality.format();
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
                    songs_text(info),
                    result,
                ]
            }
            Err(error) => [
                c.number.to_string(),
                name,
                "-".into(),
                "-".into(),
                "-".into(),
                "-".into(),
                describe(error),
            ],
        };
        rows.push(row);
    }
    let widths: Vec<usize> = (0..6)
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

#[cfg(test)]
mod table_tests {
    use super::*;
    use streamer_core::check::Checked;
    use streamer_core::playlist::Station;
    use streamer_core::stream::probe::{Container, StreamInfo};
    use streamer_core::stream::{StreamError, TrackInfo};

    fn info(container: Container, track: Option<TrackInfo>) -> StreamInfo {
        StreamInfo {
            url: "http://example.org/x".to_string(),
            container,
            content_type: None,
            sample_rate: Some(48_000),
            channels: Some(2),
            bits_per_sample: Some(16),
            bitrate_kbps: Some(900),
            track,
        }
    }

    fn checked(station: Station, result: Result<StreamInfo, StreamError>) -> Checked {
        Checked {
            number: 1,
            station,
            result,
        }
    }

    #[test]
    fn the_songs_column_says_yes_with_a_short_example_no_or_nothing() {
        let song = TrackInfo {
            artist: Some("A".repeat(40)),
            title: Some("Song".to_string()),
            ..TrackInfo::default()
        };
        let yes = songs_text(&info(Container::OggFlac, Some(song)));
        assert!(yes.starts_with("yes (A"), "{yes}");
        assert_eq!(yes.chars().count(), "yes ()".len() + 32);
        assert_eq!(songs_text(&info(Container::OggFlac, None)), "no");
        assert_eq!(songs_text(&info(Container::OggOpus, None)), "-");
    }

    #[test]
    fn a_stream_that_differs_from_the_playlist_is_told_in_the_table() {
        let station = Station {
            name: "Jazz".to_string(),
            url: "http://example.org/x".to_string(),
            description: Some("24-bit/192 kHz | ~5580 kbps".to_string()),
            ..Station::default()
        };
        let mut out = Vec::new();
        table(
            &[
                checked(station.clone(), Ok(info(Container::OggFlac, None))),
                checked(station, Err(StreamError::Timeout)),
            ],
            &mut out,
        )
        .unwrap();
        let shown = String::from_utf8(out).unwrap();
        assert!(
            shown.contains("differs (playlist: 24-bit/192 kHz)"),
            "{shown}"
        );
        assert!(shown.contains("timed out"), "{shown}");
    }
}
