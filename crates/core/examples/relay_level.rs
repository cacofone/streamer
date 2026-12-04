//! Watches a relay: plays a station through it into a client that reads as fast as it can, and
//! prints how much audio the relay holds back, every half second.
//!
//! `cargo run -p cacofone-streamer-core --example relay_level -- <station url> [seconds] [reconnect at second]`
//!
//! With a third argument the client lets go of the stream at that second and connects again, as
//! a renderer does when it restarts a stream, and the time to the first bytes is printed.

use std::net::{IpAddr, Ipv4Addr};
use std::time::{Duration, Instant};

use streamer_core::stream::{Conversion, Relay};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut args = std::env::args().skip(1);
    let station = args.next().expect("a station url");
    let seconds: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(25);
    let reconnect_at: Option<u64> = args.next().and_then(|s| s.parse().ok());
    let local = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let relay = Relay::start(&station, Conversion::OggFlacToFlac, "audio/flac", local)
        .await
        .expect("the relay starts");
    let url = url::Url::parse(relay.url()).unwrap();
    let mut socket = TcpStream::connect((url.host_str().unwrap(), url.port().unwrap()))
        .await
        .unwrap();
    socket
        .write_all(format!("GET {} HTTP/1.0\r\n\r\n", url.path()).as_bytes())
        .await
        .unwrap();

    let started = Instant::now();
    let mut reconnected = false;
    let mut received = 0usize;
    let mut buffer = vec![0u8; 64 * 1024];
    let mut next_report = Duration::ZERO;
    println!("{:>6}  {:>10}  {:>14}", "time", "received", "held back");
    while started.elapsed() < Duration::from_secs(seconds) {
        if let Some(at) = reconnect_at
            && !reconnected
            && started.elapsed() >= Duration::from_secs(at)
        {
            reconnected = true;
            drop(socket);
            let asked = Instant::now();
            socket = TcpStream::connect((url.host_str().unwrap(), url.port().unwrap()))
                .await
                .unwrap();
            socket
                .write_all(format!("GET {} HTTP/1.0\r\n\r\n", url.path()).as_bytes())
                .await
                .unwrap();
            // the first bytes after the headers
            let mut first = vec![0u8; 4096];
            let mut got = 0;
            while got < 100 {
                let n = socket.read(&mut first[got..]).await.unwrap();
                if n == 0 {
                    break;
                }
                got += n;
            }
            println!(
                "--- connected again: the first {got} bytes came after {:.0} ms; the relay was asked {} times and holds {:.1} s",
                asked.elapsed().as_secs_f64() * 1000.0,
                relay.connections(),
                relay.buffered().as_secs_f64()
            );
        }
        // the client takes whatever is there at once, like a renderer filling its own buffer
        if let Ok(Ok(n)) =
            tokio::time::timeout(Duration::from_millis(100), socket.read(&mut buffer)).await
        {
            if n == 0 {
                break;
            }
            received += n;
        }
        if started.elapsed() >= next_report {
            println!(
                "{:>5.1}s  {:>8} kB  {:>12.1} s",
                started.elapsed().as_secs_f64(),
                received / 1000,
                relay.buffered().as_secs_f64()
            );
            next_report += Duration::from_millis(500);
        }
    }
}
