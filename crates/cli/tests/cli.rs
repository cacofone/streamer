//! The `streamer` program itself, run as a process: what it prints, and how it fails. Nothing
//! here searches the network for a speaker that exists: a speaker is only asked for by a name
//! that no speaker has.
#![allow(clippy::unwrap_used)] // an integration test fails by panicking

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const STATION_BODY: &[u8] = include_bytes!("../../core/tests/fixtures/flac/tone440.oga");

fn streamer(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_streamer"))
        .args(args)
        .output()
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).to_string()
}

/// A station that answers every request with an Ogg FLAC stream, for as long as the test runs.
fn station() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let Ok(mut socket) = socket else { return };
            std::thread::spawn(move || {
                let mut buffer = [0u8; 2048];
                let _ = socket.read(&mut buffer);
                let _ = socket.write_all(b"HTTP/1.0 200 OK\r\nContent-Type: audio/ogg\r\n\r\n");
                let _ = socket.write_all(STATION_BODY);
            });
        }
    });
    format!("http://127.0.0.1:{port}/live")
}

/// A playlist of one station that works and one that does not exist, in a folder of its own.
fn playlist(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("streamer-cli-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("stations.m3u");
    std::fs::write(
        &path,
        format!(
            "#EXTM3U\n#EXTINF:-1,Tone FM\n{}\n#EXTINF:-1,Nobody FM\nhttp://127.0.0.1:1/none\n",
            station()
        ),
    )
    .unwrap();
    path
}

fn arg(path: &Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn the_stations_are_listed_with_their_numbers() {
    let list = playlist("list");
    let out = streamer(&["stations", "--playlist", arg(&list)]);
    assert!(out.status.success());
    let shown = text(&out.stdout);
    assert!(shown.contains("1  Tone FM"), "{shown}");
    assert!(shown.contains("2  Nobody FM"), "{shown}");
}

#[test]
fn a_playlist_that_is_not_there_is_an_error_on_stderr_and_a_failure() {
    let out = streamer(&["stations", "--playlist", "/no/such/playlist.m3u"]);
    assert!(!out.status.success());
    assert!(
        text(&out.stderr).starts_with("error: "),
        "{}",
        text(&out.stderr)
    );
    assert!(out.stdout.is_empty());
}

#[test]
fn a_check_says_what_each_stream_is_and_what_is_wrong_with_the_others() {
    let list = playlist("check");
    let out = streamer(&["check", "--playlist", arg(&list), "--measure", "0"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let shown = text(&out.stdout);
    assert!(
        shown.contains("Tone FM") && shown.contains("Ogg FLAC"),
        "{shown}"
    );
    assert!(shown.contains("Nobody FM"), "{shown}");
    assert!(text(&out.stderr).contains("Checking 2 stream(s)"));
}

#[test]
fn a_check_can_print_json_and_check_one_station() {
    let list = playlist("json");
    let out = streamer(&[
        "check",
        "--playlist",
        arg(&list),
        "--measure",
        "0",
        "--json",
        "tone",
    ]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let lines: Vec<String> = text(&out.stdout).lines().map(str::to_string).collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    let station: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
    assert_eq!(station["name"], "Tone FM");
    assert_eq!(station["status"], "ok");
    assert_eq!(station["container"], "Ogg FLAC");
    // no table and no "Checking" line when it is JSON
    assert!(!text(&out.stderr).contains("Checking"));
}

#[test]
fn a_check_of_a_station_that_is_not_in_the_list_fails() {
    let list = playlist("nostation");
    let out = streamer(&["check", "--playlist", arg(&list), "zzz-nothing"]);
    assert!(!out.status.success());
    assert!(text(&out.stderr).contains("no single station matches"));
}

#[test]
fn a_check_with_update_writes_what_it_found_into_the_playlist() {
    let list = playlist("update");
    let out = streamer(&[
        "check",
        "--playlist",
        arg(&list),
        "--measure",
        "0",
        "--update",
    ]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let written = std::fs::read_to_string(&list).unwrap();
    assert!(written.contains("x-container=\"Ogg FLAC\""), "{written}");
    assert!(written.contains("x-status=\"ok\""), "{written}");
}

#[test]
fn a_speaker_that_does_not_exist_is_an_error_and_a_play_of_an_unknown_station_fails_first() {
    let list = playlist("play");
    let out = streamer(&[
        "play",
        "zzz-nothing",
        "--playlist",
        arg(&list),
        "--device",
        "zzz",
        "--timeout",
        "1",
    ]);
    assert!(!out.status.success());
    let stderr = text(&out.stderr);
    assert!(stderr.starts_with("error: "), "{stderr}");
    // the station is looked up before the network is searched
    assert!(!stderr.contains("no renderers"), "{stderr}");
}

#[test]
fn the_volume_must_be_a_level_or_a_step() {
    let out = streamer(&["volume", "loud", "--device", "zzz"]);
    assert!(!out.status.success());
    assert!(
        text(&out.stderr).contains("is not a volume"),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn help_and_the_version_are_printed() {
    let help = streamer(&["--help"]);
    assert!(help.status.success());
    assert!(text(&help.stdout).contains("Usage: streamer"));
    assert!(streamer(&["--version"]).status.success());
}

#[test]
fn every_command_that_needs_a_speaker_says_when_the_one_that_was_named_is_not_there() {
    // a name that no speaker has: the search runs for a second, and nothing is touched
    let commands: [&[&str]; 9] = [
        &["stop"],
        &["status"],
        &["pause"],
        &["next"],
        &["previous"],
        &["seek", "1:30"],
        &["volume", "+5"],
        &["mute"],
        &["unmute"],
    ];
    let handles: Vec<_> = commands
        .iter()
        .map(|command| {
            let mut args: Vec<String> = command.iter().map(ToString::to_string).collect();
            args.extend(["--device", "zzz-no-such-speaker", "--timeout", "1"].map(String::from));
            std::thread::spawn(move || {
                let refs: Vec<&str> = args.iter().map(String::as_str).collect();
                (args.clone(), streamer(&refs))
            })
        })
        .collect();
    for handle in handles {
        let (args, out) = handle.join().unwrap();
        assert!(!out.status.success(), "{args:?}");
        let stderr = text(&out.stderr);
        assert!(
            stderr.contains("no renderer matches \"zzz-no-such-speaker\"")
                || stderr.contains("no renderers found"),
            "{args:?}: {stderr}"
        );
    }
}

#[test]
fn more_detail_is_asked_for_with_v() {
    let list = playlist("verbose");
    for flags in [&["-v"][..], &["-vv"], &["-vvv"]] {
        let mut args = flags.to_vec();
        args.extend(["stations", "--playlist", arg(&list)]);
        assert!(streamer(&args).status.success(), "{flags:?}");
    }
}

#[test]
fn an_interface_that_does_not_exist_is_told_with_a_hint() {
    let out = streamer(&[
        "discover",
        "--interface",
        "no-such-interface0",
        "--timeout",
        "1",
    ]);
    assert!(!out.status.success());
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains("error: no usable network interface"),
        "{stderr}"
    );
    assert!(
        stderr.contains("hint: check your network connection"),
        "{stderr}"
    );
}

#[test]
fn a_search_that_is_ended_with_ctrl_c_ends_cleanly() {
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_streamer"))
        .args(["discover", "--watch", "--json"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(700));
    std::process::Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .unwrap();
    let status = child.wait().unwrap();
    // a computer with no network interface ends by itself, with the error
    assert!(status.success() || status.code() == Some(1), "{status:?}");
}
