//! How `streamer-tui` fails before it takes over the terminal.
#![allow(clippy::unwrap_used)] // an integration test fails by panicking

use std::process::Command;

fn run(args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_streamer-tui"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

#[test]
fn a_playlist_that_is_not_there_is_an_error_and_the_screen_is_left_alone() {
    let (ok, stderr) = run(&["--playlist", "/no/such/playlist.m3u"]);
    assert!(!ok);
    assert!(stderr.starts_with("error: "), "{stderr}");
}

#[test]
fn a_log_file_that_cannot_be_written_is_an_error() {
    let dir = std::env::temp_dir().join(format!("tui-start-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let playlist = dir.join("stations.m3u");
    std::fs::write(
        &playlist,
        "#EXTM3U\n#EXTINF:-1,Jazz\nhttp://example.org/jazz\n",
    )
    .unwrap();
    let (ok, stderr) = run(&[
        "--playlist",
        playlist.to_str().unwrap(),
        "--log",
        "/no/such/folder/log.txt",
    ]);
    assert!(!ok);
    assert!(
        stderr.contains("cannot write /no/such/folder/log.txt"),
        "{stderr}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn help_and_the_version_are_printed() {
    let (ok, _) = run(&["--help"]);
    assert!(ok);
    let (ok, _) = run(&["--version"]);
    assert!(ok);
}
