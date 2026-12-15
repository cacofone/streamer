//! The `fake-upnp` program, run as a process.
#![allow(clippy::unwrap_used)] // an integration test fails by panicking

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};

fn fake(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fake-upnp"));
    command.args(args);
    command
}

#[test]
fn the_presets_are_listed_and_the_hostile_ones_are_marked() {
    let out = fake(&["--list"]).output().unwrap();
    assert!(out.status.success());
    let shown = String::from_utf8_lossy(&out.stdout);
    assert!(shown.contains("renderer-flat"), "{shown}");
    assert!(shown.contains("(hostile: for tests of limits)"), "{shown}");
}

#[test]
fn an_unknown_preset_and_a_public_address_are_refused() {
    let out = fake(&["--preset", "no-such-preset"]).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("unknown preset 'no-such-preset'"));

    let out = fake(&["--bind", "8.8.8.8", "--no-multicast"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("refuses to listen on public addresses"));
}

#[test]
fn a_port_that_does_not_fit_the_count_is_refused() {
    let out = fake(&[
        "--bind",
        "127.0.0.1",
        "--no-multicast",
        "--port",
        "65535",
        "--count",
        "2",
    ])
    .output()
    .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("above 65535"));
}

#[test]
fn two_devices_are_served_and_ctrl_c_ends_the_program() {
    let mut child = fake(&[
        "--bind",
        "127.0.0.1",
        "--no-multicast",
        "--count",
        "2",
        "--name",
        "Test Speaker",
        "--verbose",
    ])
    .stderr(Stdio::piped())
    .spawn()
    .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let mut locations = Vec::new();
    for line in lines.by_ref() {
        let line = line.unwrap();
        if let Some(at) = line.find(" at http://") {
            locations.push(line[at + 4..].to_string());
        }
        if line.contains("multicast is off") {
            break;
        }
    }
    assert_eq!(locations.len(), 2, "{locations:?}");
    for location in &locations {
        let address = location
            .trim_start_matches("http://")
            .split('/')
            .next()
            .unwrap();
        let path = location
            .trim_start_matches("http://")
            .trim_start_matches(address);
        let mut socket = TcpStream::connect(address).unwrap();
        // the device keeps the connection open: what has come by then is the answer
        socket
            .set_read_timeout(Some(std::time::Duration::from_millis(500)))
            .unwrap();
        write!(socket, "GET {path} HTTP/1.0\r\nHost: {address}\r\n\r\n").unwrap();
        let mut body = String::new();
        let _ = socket.read_to_string(&mut body);
        assert!(body.contains("Test Speaker"), "{body}");
    }
    // the requests are logged
    let logged = lines
        .by_ref()
        .take(40)
        .map(Result::unwrap)
        .any(|l| l.starts_with("http GET"));
    assert!(logged, "the requests were told");
    let status = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(status.success());
    assert!(child.wait().unwrap().success());
}
