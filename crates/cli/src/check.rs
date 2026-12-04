//! The `check` command: look at the real stream of every station and report (and, if asked,
//! record in the playlist) what it is and how good it is.

use std::io::Write;
use std::time::Duration;

use clap::Args;
use serde::Serialize;
use streamer_core::check::{
    CheckOptions, Checked, check_stations, describe, quality, today, write_atomically,
};
use streamer_core::playlist::{self, MAX_PLAYLIST_BYTES, Station};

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
        let date = today();
        let updates: std::collections::HashMap<&str, Vec<(String, String)>> = checked
            .iter()
            .map(|c| (c.station.url.as_str(), c.attributes(&date)))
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
