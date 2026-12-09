//! `fake-upnp`: a simulated UPnP/DLNA device on the real network.
//!
//! Any control point on the LAN can find it: `streamer devices`, a phone app, a media player. It serves a
//! synthetic description (see `--list`), answers `M-SEARCH`, announces itself with `NOTIFY`
//! and says goodbye on Ctrl-C. Synthetic identities only; nothing here belongs to a real
//! product.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::process::ExitCode;
use std::time::Duration;

use clap::Parser;
use streamer_core::ssdp::socket::{
    bind_listener_socket, bind_search_socket, join_group, list_interfaces, multicast_target,
};
use streamer_testkit::device::FakeDevice;
use streamer_testkit::presets::Preset;
use streamer_testkit::ssdp::{Notification, is_local_source};
use tokio::net::UdpSocket;

/// Simulate UPnP/DLNA devices on the local network.
#[derive(Debug, Parser)]
#[command(name = "fake-upnp", version, about)]
struct Args {
    /// Which device to simulate (see --list).
    #[arg(long, default_value = "renderer-flat")]
    preset: String,
    /// Friendly name of the device (default depends on the preset).
    #[arg(long)]
    name: Option<String>,
    /// Interface address to use (default: the first suitable interface).
    #[arg(long)]
    bind: Option<Ipv4Addr>,
    /// HTTP port of the first device (0 = any free port); further devices use the next ports.
    #[arg(long, default_value_t = 0)]
    port: u16,
    /// How many devices to simulate, named "NAME 1" to "NAME n".
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u16).range(1..=50))]
    count: u16,
    /// Seconds in the announced `max-age`.
    #[arg(long, default_value_t = 1800)]
    max_age: u64,
    /// Seconds between announcements (default: half of max-age, at least 1).
    #[arg(long)]
    announce_interval: Option<u64>,
    /// Serve HTTP and answer unicast searches only; do not touch multicast.
    #[arg(long)]
    no_multicast: bool,
    /// Print the preset names and exit.
    #[arg(long)]
    list: bool,
    /// Log more detail.
    #[arg(short, long)]
    verbose: bool,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args = Args::parse();
    if args.list {
        for preset in Preset::ALL {
            let note = if preset.is_hostile() {
                " (hostile: for tests of limits)"
            } else {
                ""
            };
            println!("{}{note}", preset.name());
        }
        return ExitCode::SUCCESS;
    }
    match run(args).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("fake-upnp: {message}");
            ExitCode::from(1)
        }
    }
}

fn default_name(preset: Preset) -> String {
    format!("Cacofone Test {}", preset.name())
}

fn pick_interface(requested: Option<Ipv4Addr>) -> Result<Ipv4Addr, String> {
    let ip = match requested {
        Some(ip) => ip,
        None => list_interfaces(None)
            .map_err(|e| e.to_string())?
            .first()
            .map(|i| i.addr)
            .ok_or("no suitable network interface found; use --bind <ip> (or --bind 127.0.0.1 --no-multicast)")?,
    };
    if !is_local_source(IpAddr::V4(ip)) {
        return Err(format!(
            "{ip} is not a local-network address; the simulator refuses to listen on public addresses"
        ));
    }
    Ok(ip)
}

async fn run(args: Args) -> Result<(), String> {
    let preset = Preset::from_name(&args.preset)
        .ok_or_else(|| format!("unknown preset '{}'; see --list", args.preset))?;
    let ip = pick_interface(args.bind)?;
    let base = args.name.clone().unwrap_or_else(|| default_name(preset));
    let interval = Duration::from_secs(
        args.announce_interval
            .unwrap_or(args.max_age / 2)
            .clamp(1, 86_400),
    );

    let mut devices = Vec::new();
    for n in 0..args.count {
        let name = if args.count == 1 {
            base.clone()
        } else {
            format!("{base} {}", n + 1)
        };
        let port = if args.port == 0 {
            0
        } else {
            args.port
                .checked_add(n)
                .ok_or("--port plus --count is above 65535")?
        };
        let spec = preset.build(&name);
        let (socket, notifier) = if args.no_multicast {
            let socket = UdpSocket::bind(SocketAddr::new(IpAddr::V4(ip), 0))
                .await
                .map_err(|e| format!("cannot open the SSDP socket: {e}"))?;
            (socket, None)
        } else {
            let listener = bind_listener_socket()
                .map_err(|e| format!("cannot listen on the SSDP port 1900: {e}"))?;
            join_group(&listener, ip)
                .map_err(|e| format!("cannot join the SSDP group on {ip}: {e}"))?;
            let notifier = bind_search_socket(ip)
                .map_err(|e| format!("cannot open the announcement socket on {ip}: {e}"))?;
            // Unlike the search sockets of streamer, the simulator wants its own announcements
            // looped back, so that a control point on the same machine sees them.
            notifier
                .set_multicast_loop_v4(true)
                .map_err(|e| format!("cannot enable multicast loopback: {e}"))?;
            (listener, Some(notifier))
        };
        let device = FakeDevice::start_with(
            spec,
            SocketAddr::new(IpAddr::V4(ip), port),
            socket,
            notifier,
        )
        .await
        .map_err(|e| format!("cannot start '{name}': {e}"))?;
        device.set_max_age(args.max_age);
        if !args.no_multicast {
            // never wait longer than the 2 seconds SSDP recommends as the cap
            device.set_ssdp_max_delay(Duration::from_secs(2));
        }
        eprintln!(
            "serving '{name}' ({}) at {}",
            preset.name(),
            device.location()
        );
        eprintln!("  uuids: {}", device.uuids().join(", "));
        if args.no_multicast {
            eprintln!("  unicast SSDP at {}", device.ssdp_addr());
        }
        devices.push(device);
    }

    let target = multicast_target();
    if args.no_multicast {
        eprintln!("multicast is off; press Ctrl-C to stop");
    } else {
        eprintln!(
            "announcing every {}s on {ip}; press Ctrl-C to stop",
            interval.as_secs()
        );
        for _ in 0..3 {
            announce(&devices, target, Notification::Alive).await;
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    let mut announce_timer = tokio::time::interval(interval);
    announce_timer.tick().await;
    let mut log_timer = tokio::time::interval(Duration::from_millis(200));
    let mut seen: Vec<(usize, usize)> = vec![(0, 0); devices.len()];
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            _ = announce_timer.tick(), if !args.no_multicast => {
                announce(&devices, target, Notification::Alive).await;
                if args.verbose {
                    eprintln!("announced alive");
                }
            }
            _ = log_timer.tick() => log_new(&devices, &mut seen),
        }
    }

    if !args.no_multicast {
        announce(&devices, target, Notification::ByeBye).await;
        eprintln!("said goodbye");
    }
    for device in devices {
        device.stop().await;
    }
    Ok(())
}

async fn announce(devices: &[FakeDevice], to: SocketAddr, kind: Notification) {
    for device in devices {
        if let Err(error) = device.announce(to, kind).await {
            eprintln!("announcement failed: {error}");
        }
    }
}

/// Prints the searches and HTTP requests that arrived since the last call.
fn log_new(devices: &[FakeDevice], seen: &mut [(usize, usize)]) {
    for (index, device) in devices.iter().enumerate() {
        let searches = device.searches_from();
        for (from, target) in searches.iter().skip(seen[index].0) {
            eprintln!("search from {from}: {target}");
        }
        seen[index].0 = searches.len();
        let requests = device.requests();
        for request in requests.iter().skip(seen[index].1) {
            eprintln!(
                "http {} {} from {}",
                request.method, request.path, request.peer
            );
        }
        seen[index].1 = requests.len();
    }
}
