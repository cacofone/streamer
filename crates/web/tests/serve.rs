//! `streamer-web` as a process: it serves the page, ends with Ctrl-C, and says why it cannot
//! start.
#![allow(clippy::unwrap_used)] // an integration test fails by panicking

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};

fn get(address: &str, path: &str) -> String {
    let mut socket = TcpStream::connect(address).unwrap();
    write!(
        socket,
        "GET {path} HTTP/1.0\r\nHost: {address}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut body = String::new();
    socket.read_to_string(&mut body).unwrap();
    body
}

#[test]
fn the_page_is_served_and_ctrl_c_ends_the_program() {
    let dir = std::env::temp_dir().join(format!("web-serve-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("log.txt");
    let mut child = Command::new(env!("CARGO_BIN_EXE_streamer-web"))
        .args([
            "--listen",
            "127.0.0.1:0",
            "--playlist",
            "/no/such/playlist.m3u",
            "--config",
            dir.join("config.toml").to_str().unwrap(),
            "--log",
            log.to_str().unwrap(),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let first = lines.next().unwrap().unwrap();
    let address = first
        .strip_prefix("Cacofone Streamer is at http://")
        .and_then(|rest| rest.strip_suffix('/'))
        .unwrap_or_else(|| panic!("where the page is: {first:?}"))
        .to_string();

    let page = get(&address, "/");
    assert!(
        page.starts_with("HTTP/1.0 200") || page.starts_with("HTTP/1.1 200"),
        "{page}"
    );
    assert!(page.to_lowercase().contains("<html"), "the page itself");
    let missing = get(&address, "/no/such/page");
    assert!(missing.contains(" 404 "), "{missing}");

    // Ctrl-C: the program ends by itself, and with success
    let status = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(status.success());
    let ended = child.wait().unwrap();
    assert!(ended.success(), "{ended:?}");
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    assert!(stderr.contains("starting without stations"), "{stderr}");
    assert!(log.exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_address_that_cannot_be_listened_on_is_an_error() {
    let out = Command::new(env!("CARGO_BIN_EXE_streamer-web"))
        .args([
            "--listen",
            "203.0.113.1:80",
            "--playlist",
            "/no/such/playlist.m3u",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("cannot listen on 203.0.113.1:80"),
        "{stderr}"
    );
}

#[test]
fn a_log_file_that_cannot_be_written_is_an_error() {
    let out = Command::new(env!("CARGO_BIN_EXE_streamer-web"))
        .args([
            "--log",
            "/no/such/folder/log.txt",
            "--playlist",
            "/no/such/playlist.m3u",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot write"));
}
