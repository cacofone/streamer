//! SSDP packets for fake devices: building, matching and a responder.
//!
//! Everything is built from plain strings, independently of `streamer-core`.

use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::net::UdpSocket;
use tokio::task::JoinHandle;

use crate::xml::DeviceSpec;

/// One thing a device announces: a notification type and its unique service name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Announcement {
    /// The `NT` (notify) or `ST` (search response) value.
    pub nt: String,
    /// The `USN` value.
    pub usn: String,
}

/// All announcements of a device, in the order real devices send them: the root device
/// (`upnp:rootdevice`, its uuid, its type), then each embedded device (uuid, type), then the
/// services of every device.
pub fn announcements(spec: &DeviceSpec) -> Vec<Announcement> {
    let root = &spec.root;
    let mut list = vec![
        Announcement {
            nt: "upnp:rootdevice".to_string(),
            usn: format!("uuid:{}::upnp:rootdevice", root.uuid),
        },
        Announcement {
            nt: format!("uuid:{}", root.uuid),
            usn: format!("uuid:{}", root.uuid),
        },
        Announcement {
            nt: root.device_type.clone(),
            usn: format!("uuid:{}::{}", root.uuid, root.device_type),
        },
    ];
    let nodes = spec.nodes();
    for node in nodes.iter().skip(1) {
        list.push(Announcement {
            nt: format!("uuid:{}", node.uuid),
            usn: format!("uuid:{}", node.uuid),
        });
        list.push(Announcement {
            nt: node.device_type.clone(),
            usn: format!("uuid:{}::{}", node.uuid, node.device_type),
        });
    }
    for node in &nodes {
        for service in &node.services {
            list.push(Announcement {
                nt: service.service_type.clone(),
                usn: format!("uuid:{}::{}", node.uuid, service.service_type),
            });
        }
    }
    list
}

/// The announcements that answer a search for `search_target`.
///
/// Follows the rules devices use: `ssdp:all` matches everything, `upnp:rootdevice` the root
/// device, `uuid:...` that device, and a type URN matches types of the same name with the same
/// or a **higher** version (a device of version 3 answers a search for version 1). The answer
/// carries the requested search target.
pub fn matching(spec: &DeviceSpec, search_target: &str) -> Vec<Announcement> {
    let wanted = search_target.trim();
    let all = announcements(spec);
    if wanted.eq_ignore_ascii_case("ssdp:all") {
        return all;
    }
    if wanted.eq_ignore_ascii_case("upnp:rootdevice") {
        return all.into_iter().take(1).collect();
    }
    if wanted.len() >= 5 && wanted[..5].eq_ignore_ascii_case("uuid:") {
        return all
            .into_iter()
            .filter(|a| a.nt.eq_ignore_ascii_case(wanted) && a.usn.len() == a.nt.len())
            .collect();
    }
    let Some((wanted_prefix, wanted_version)) = split_version(wanted) else {
        return Vec::new();
    };
    all.into_iter()
        .filter(|a| a.nt.starts_with("urn:"))
        .filter_map(|a| {
            let (prefix, version) = split_version(&a.nt)?;
            if prefix.eq_ignore_ascii_case(wanted_prefix) && version >= wanted_version {
                let uuid_part = a.usn.split("::").next().unwrap_or_default().to_string();
                Some(Announcement {
                    nt: wanted.to_string(),
                    usn: format!("{uuid_part}::{wanted}"),
                })
            } else {
                None
            }
        })
        .collect()
}

fn split_version(urn: &str) -> Option<(&str, u32)> {
    let (prefix, version) = urn.rsplit_once(':')?;
    Some((prefix, version.parse().ok()?))
}

/// A parsed `M-SEARCH` request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MSearch {
    /// The search target (`ST`).
    pub st: String,
    /// The maximum wait in seconds (`MX`, 3 if missing or invalid).
    pub mx: u64,
}

/// Parses an `M-SEARCH` request. Returns `None` for anything else.
pub fn parse_msearch(data: &[u8]) -> Option<MSearch> {
    let text = String::from_utf8_lossy(data);
    let mut lines = text.split('\n').map(|l| l.trim_end_matches('\r'));
    let first = lines.next()?;
    if !first
        .split_whitespace()
        .next()?
        .eq_ignore_ascii_case("M-SEARCH")
    {
        return None;
    }
    let mut st = None;
    let mut mx = 3;
    let mut man = false;
    for line in lines {
        if line.trim().is_empty() {
            break;
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "st" => st = Some(value.to_string()),
            "mx" => mx = value.parse().unwrap_or(3),
            "man" => man = value.contains("ssdp:discover"),
            _ => {}
        }
    }
    if !man {
        return None;
    }
    Some(MSearch { st: st?, mx })
}

/// An answer to a search (`HTTP/1.1 200 OK`).
pub fn search_response(
    location: &str,
    server: Option<&str>,
    max_age: u64,
    announcement: &Announcement,
) -> String {
    let mut packet = format!(
        "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age={max_age}\r\nEXT:\r\nLOCATION: {location}\r\n"
    );
    if let Some(server) = server {
        packet.push_str(&format!("SERVER: {server}\r\n"));
    }
    packet.push_str(&format!(
        "ST: {}\r\nUSN: {}\r\n\r\n",
        announcement.nt, announcement.usn
    ));
    packet
}

/// The kind of a `NOTIFY` message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notification {
    /// `ssdp:alive`
    Alive,
    /// `ssdp:byebye`
    ByeBye,
}

/// A `NOTIFY` packet. A goodbye carries no `LOCATION`, `CACHE-CONTROL` or `SERVER`.
pub fn notify_packet(
    location: &str,
    server: Option<&str>,
    max_age: u64,
    announcement: &Announcement,
    kind: Notification,
) -> String {
    let mut packet = String::from("NOTIFY * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\n");
    if kind == Notification::Alive {
        packet.push_str(&format!(
            "CACHE-CONTROL: max-age={max_age}\r\nLOCATION: {location}\r\n"
        ));
    }
    let nts = match kind {
        Notification::Alive => "ssdp:alive",
        Notification::ByeBye => "ssdp:byebye",
    };
    packet.push_str(&format!("NT: {}\r\nNTS: {nts}\r\n", announcement.nt));
    if kind == Notification::Alive
        && let Some(server) = server
    {
        packet.push_str(&format!("SERVER: {server}\r\n"));
    }
    packet.push_str(&format!("USN: {}\r\n\r\n", announcement.usn));
    packet
}

#[derive(Debug)]
struct Shared {
    spec: DeviceSpec,
    location: Mutex<String>,
    server: Mutex<Option<String>>,
    max_age: AtomicU64,
    max_delay_ms: AtomicU64,
    searches: Mutex<Vec<(SocketAddr, String)>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An SSDP responder on a loopback UDP socket.
///
/// It answers `M-SEARCH` requests sent to its address by unicast, and can send
/// `NOTIFY` packets to any address.
#[derive(Debug)]
pub struct SsdpResponder {
    socket: Arc<UdpSocket>,
    notifier: Arc<UdpSocket>,
    shared: Arc<Shared>,
    task: JoinHandle<()>,
}

impl SsdpResponder {
    /// Starts a responder for `spec` that announces `location`.
    pub async fn start(spec: DeviceSpec, location: String) -> io::Result<SsdpResponder> {
        let socket = UdpSocket::bind("127.0.0.1:0").await?;
        SsdpResponder::start_with(spec, location, socket, None)
    }

    /// Starts a responder on sockets the caller prepared: `socket` receives searches and
    /// answers them; `notifier` (default: the same socket) sends `NOTIFY` packets. This is
    /// how the `fake-upnp` simulator joins the multicast group.
    pub fn start_with(
        spec: DeviceSpec,
        location: String,
        socket: UdpSocket,
        notifier: Option<UdpSocket>,
    ) -> io::Result<SsdpResponder> {
        let socket = Arc::new(socket);
        let notifier = notifier.map_or_else(|| socket.clone(), Arc::new);
        let shared = Arc::new(Shared {
            server: Mutex::new(Some(spec.server_header.clone())),
            spec,
            location: Mutex::new(location),
            max_age: AtomicU64::new(1800),
            max_delay_ms: AtomicU64::new(0),
            searches: Mutex::new(Vec::new()),
        });
        let task = tokio::spawn(respond_loop(socket.clone(), shared.clone()));
        Ok(SsdpResponder {
            socket,
            notifier,
            shared,
            task,
        })
    }

    /// The UDP address searches are sent to.
    pub fn addr(&self) -> SocketAddr {
        self.socket
            .local_addr()
            .unwrap_or_else(|_| SocketAddr::from(([127, 0, 0, 1], 0)))
    }

    /// Changes the announced `LOCATION`.
    pub fn set_location(&self, location: &str) {
        *lock(&self.shared.location) = location.to_string();
    }

    /// Sets the `SERVER` header of answers, or removes it with `None`.
    pub fn set_server(&self, server: Option<&str>) {
        *lock(&self.shared.server) = server.map(str::to_string);
    }

    /// Sets the `max-age` announced.
    pub fn set_max_age(&self, secs: u64) {
        self.shared.max_age.store(secs, Ordering::Relaxed);
    }

    /// Answers searches after a random delay of up to this long (capped by the request's
    /// `MX`). Zero, the default, answers at once.
    pub fn set_max_delay(&self, delay: Duration) {
        let millis = u64::try_from(delay.as_millis()).unwrap_or(u64::MAX);
        self.shared.max_delay_ms.store(millis, Ordering::Relaxed);
    }

    /// The search targets received so far, in order.
    pub fn searches(&self) -> Vec<String> {
        lock(&self.shared.searches)
            .iter()
            .map(|(_, target)| target.clone())
            .collect()
    }

    /// The searches received so far with their senders, in order.
    pub fn searches_from(&self) -> Vec<(SocketAddr, String)> {
        lock(&self.shared.searches).clone()
    }

    /// Sends `NOTIFY` packets for everything the device announces to `to`.
    pub async fn notify(&self, to: SocketAddr, kind: Notification) -> io::Result<()> {
        let location = lock(&self.shared.location).clone();
        let server = lock(&self.shared.server).clone();
        let max_age = self.shared.max_age.load(Ordering::Relaxed);
        for announcement in announcements(&self.shared.spec) {
            let packet = notify_packet(&location, server.as_deref(), max_age, &announcement, kind);
            self.notifier.send_to(packet.as_bytes(), to).await?;
        }
        Ok(())
    }
}

impl Drop for SsdpResponder {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn respond_loop(socket: Arc<UdpSocket>, shared: Arc<Shared>) {
    let mut buffer = [0u8; 2048];
    while let Ok((length, from)) = socket.recv_from(&mut buffer).await {
        let Some(search) = parse_msearch(&buffer[..length]) else {
            continue;
        };
        if !is_local_source(from.ip()) {
            continue;
        }
        lock(&shared.searches).push((from, search.st.clone()));
        let matches = matching(&shared.spec, &search.st);
        if matches.is_empty() {
            continue;
        }
        let max_delay = shared
            .max_delay_ms
            .load(Ordering::Relaxed)
            .min(search.mx * 1000);
        let location = lock(&shared.location).clone();
        let server = lock(&shared.server).clone();
        let max_age = shared.max_age.load(Ordering::Relaxed);
        let socket = socket.clone();
        tokio::spawn(async move {
            for announcement in matches {
                if max_delay > 0 {
                    tokio::time::sleep(Duration::from_millis(pseudo_random(max_delay))).await;
                }
                let packet = search_response(&location, server.as_deref(), max_age, &announcement);
                let _ = socket.send_to(packet.as_bytes(), from).await;
            }
        });
    }
}

/// Whether an address is on a local network: private, link-local, loopback or carrier-grade
/// NAT (`100.64.0.0/10`). The simulator answers searches from such addresses only.
pub fn is_local_source(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || (o[0] == 100 && (64..=127).contains(&o[1]))
        }
        std::net::IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            v6.is_loopback() || (first & 0xffc0) == 0xfe80 || (first & 0xfe00) == 0xfc00
        }
    }
}

/// A value in `0..=max`, from the clock; good enough to spread test delays.
fn pseudo_random(max: u64) -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::from(d.subsec_nanos()));
    nanos.wrapping_mul(0x9E37_79B9_7F4A_7C15) % (max + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::{DescriptionBuilder, DeviceBuilder};

    fn spec() -> DeviceSpec {
        let tree = DeviceBuilder::new("urn:schemas-example-com:device:Box:2")
            .service("urn:schemas-upnp-org:service:ZoneControl:2")
            .child(
                DeviceBuilder::new("urn:schemas-upnp-org:device:MediaRenderer:1")
                    .service("urn:schemas-upnp-org:service:AVTransport:1")
                    .service("urn:schemas-upnp-org:service:RenderingControl:1"),
            )
            .child(
                DeviceBuilder::new("urn:schemas-upnp-org:device:MediaServer:3")
                    .service("urn:schemas-upnp-org:service:ContentDirectory:1"),
            );
        DescriptionBuilder::new("s", tree).build()
    }

    #[test]
    fn only_local_sources_are_answered() {
        let yes = [
            "10.1.2.3",
            "192.168.0.9",
            "172.16.0.1",
            "127.0.0.1",
            "169.254.3.4",
            "100.64.0.1",
            "100.127.255.1",
            "::1",
            "fe80::1",
            "fd00::5",
        ];
        let no = [
            "8.8.8.8",
            "100.63.0.1",
            "100.128.0.1",
            "172.32.0.1",
            "2001:db8::1",
            "1.1.1.1",
        ];
        for a in yes {
            assert!(is_local_source(a.parse().unwrap()), "{a}");
        }
        for a in no {
            assert!(!is_local_source(a.parse().unwrap()), "{a}");
        }
    }

    #[test]
    fn announcements_cover_root_embedded_devices_and_services() {
        let spec = spec();
        let list = announcements(&spec);
        // root: 3, embedded: 2 each, services: 4
        assert_eq!(list.len(), 3 + 2 * 2 + 4);
        let root = &spec.root.uuid;
        assert_eq!(list[0].nt, "upnp:rootdevice");
        assert_eq!(list[0].usn, format!("uuid:{root}::upnp:rootdevice"));
        assert_eq!(list[1].nt, format!("uuid:{root}"));
        assert_eq!(list[1].usn, format!("uuid:{root}"));
        assert_eq!(
            list[2].usn,
            format!("uuid:{root}::urn:schemas-example-com:device:Box:2")
        );
        let renderer = &spec.root.children[0];
        assert!(list.iter().any(|a| a.usn
            == format!(
                "uuid:{}::urn:schemas-upnp-org:service:AVTransport:1",
                renderer.uuid
            )));
    }

    #[test]
    fn matching_by_target_kind() {
        let spec = spec();
        assert_eq!(
            matching(&spec, "ssdp:all").len(),
            announcements(&spec).len()
        );

        let root = matching(&spec, "upnp:rootdevice");
        assert_eq!(root.len(), 1);
        assert_eq!(root[0].nt, "upnp:rootdevice");

        let renderer_uuid = format!("uuid:{}", spec.root.children[0].uuid);
        let by_uuid = matching(&spec, &renderer_uuid);
        assert_eq!(by_uuid.len(), 1);
        assert_eq!(by_uuid[0].usn, renderer_uuid);
        assert!(matching(&spec, "uuid:00000000-0000-0000-0000-000000000000").is_empty());

        let by_type = matching(&spec, "urn:schemas-upnp-org:device:MediaRenderer:1");
        assert_eq!(by_type.len(), 1);
        assert_eq!(by_type[0].nt, "urn:schemas-upnp-org:device:MediaRenderer:1");
        assert_eq!(
            by_type[0].usn,
            format!(
                "uuid:{}::urn:schemas-upnp-org:device:MediaRenderer:1",
                spec.root.children[0].uuid
            )
        );

        let by_service = matching(&spec, "urn:schemas-upnp-org:service:RenderingControl:1");
        assert_eq!(by_service.len(), 1);

        assert!(matching(&spec, "urn:schemas-upnp-org:device:Nothing:1").is_empty());
        assert!(matching(&spec, "garbage").is_empty());
        assert!(matching(&spec, "").is_empty());
    }

    #[test]
    fn a_higher_version_answers_older_searches_but_not_the_reverse() {
        let spec = spec();
        // the server is version 3: searches for 1, 2 and 3 match, 4 does not
        for version in 1..=3 {
            let st = format!("urn:schemas-upnp-org:device:MediaServer:{version}");
            let found = matching(&spec, &st);
            assert_eq!(found.len(), 1, "{st}");
            assert_eq!(found[0].nt, st, "the answer carries the requested target");
            assert!(found[0].usn.ends_with(&format!("::{st}")));
        }
        assert!(matching(&spec, "urn:schemas-upnp-org:device:MediaServer:4").is_empty());
    }

    #[test]
    fn msearch_parsing() {
        let request = b"M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: ssdp:all\r\n\r\n";
        assert_eq!(
            parse_msearch(request),
            Some(MSearch {
                st: "ssdp:all".into(),
                mx: 2
            })
        );
        // case, spacing, missing and bad MX
        let sloppy =
            b"m-search * HTTP/1.1\nman: \"ssdp:discover\"\nst:  upnp:rootdevice \nmx: abc\n\n";
        assert_eq!(
            parse_msearch(sloppy),
            Some(MSearch {
                st: "upnp:rootdevice".into(),
                mx: 3
            })
        );
        // not searches, or incomplete ones
        assert_eq!(parse_msearch(b"NOTIFY * HTTP/1.1\r\n\r\n"), None);
        assert_eq!(
            parse_msearch(b"M-SEARCH * HTTP/1.1\r\nST: ssdp:all\r\n\r\n"),
            None
        );
        assert_eq!(
            parse_msearch(b"M-SEARCH * HTTP/1.1\r\nMAN: \"ssdp:discover\"\r\n\r\n"),
            None
        );
        assert_eq!(parse_msearch(b""), None);
        assert_eq!(parse_msearch(&[0xff, 0xfe]), None);
    }

    #[test]
    fn response_packets() {
        let announcement = Announcement {
            nt: "upnp:rootdevice".into(),
            usn: "uuid:abc::upnp:rootdevice".into(),
        };
        let packet = search_response(
            "http://127.0.0.1:1/d.xml",
            Some("Linux"),
            900,
            &announcement,
        );
        assert_eq!(
            packet,
            "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=900\r\nEXT:\r\n\
             LOCATION: http://127.0.0.1:1/d.xml\r\nSERVER: Linux\r\n\
             ST: upnp:rootdevice\r\nUSN: uuid:abc::upnp:rootdevice\r\n\r\n"
        );
        let without_server = search_response("http://h/d.xml", None, 5, &announcement);
        assert!(!without_server.contains("SERVER"));
    }

    #[test]
    fn notify_packets() {
        let announcement = Announcement {
            nt: "upnp:rootdevice".into(),
            usn: "uuid:abc::upnp:rootdevice".into(),
        };
        let alive = notify_packet(
            "http://h/d.xml",
            Some("Linux"),
            900,
            &announcement,
            Notification::Alive,
        );
        assert!(alive.starts_with("NOTIFY * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\n"));
        assert!(alive.contains("CACHE-CONTROL: max-age=900\r\n"));
        assert!(alive.contains("LOCATION: http://h/d.xml\r\n"));
        assert!(alive.contains("NT: upnp:rootdevice\r\nNTS: ssdp:alive\r\n"));
        assert!(alive.contains("SERVER: Linux\r\n"));
        assert!(alive.ends_with("USN: uuid:abc::upnp:rootdevice\r\n\r\n"));

        let bye = notify_packet(
            "http://h/d.xml",
            Some("Linux"),
            900,
            &announcement,
            Notification::ByeBye,
        );
        assert!(bye.contains("NTS: ssdp:byebye\r\n"));
        assert!(!bye.contains("LOCATION"));
        assert!(!bye.contains("CACHE-CONTROL"));
        assert!(!bye.contains("SERVER"));
        assert!(bye.ends_with("\r\n\r\n"));
    }

    async fn ask(responder: &SsdpResponder, st: &str) -> Vec<String> {
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let request = format!(
            "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: {st}\r\n\r\n"
        );
        client
            .send_to(request.as_bytes(), responder.addr())
            .await
            .unwrap();
        let mut answers = Vec::new();
        let mut buffer = [0u8; 2048];
        while let Ok(Ok((length, _))) =
            tokio::time::timeout(Duration::from_millis(300), client.recv_from(&mut buffer)).await
        {
            answers.push(String::from_utf8_lossy(&buffer[..length]).into_owned());
        }
        answers
    }

    #[tokio::test]
    async fn the_responder_answers_matching_searches_only() {
        let spec = spec();
        let responder = SsdpResponder::start(spec.clone(), "http://127.0.0.1:9/d.xml".into())
            .await
            .unwrap();

        let all = ask(&responder, "ssdp:all").await;
        assert_eq!(all.len(), announcements(&spec).len());
        assert!(all.iter().all(|a| a.starts_with("HTTP/1.1 200 OK\r\n")));
        assert!(
            all.iter()
                .all(|a| a.contains("LOCATION: http://127.0.0.1:9/d.xml\r\n"))
        );
        assert!(
            all.iter()
                .all(|a| a.contains("SERVER: fake-upnp/0 UPnP/1.1\r\n"))
        );

        assert_eq!(ask(&responder, "upnp:rootdevice").await.len(), 1);
        assert!(
            ask(&responder, "urn:nothing:device:Here:1")
                .await
                .is_empty()
        );
        assert_eq!(
            responder.searches(),
            ["ssdp:all", "upnp:rootdevice", "urn:nothing:device:Here:1"]
        );
    }

    #[tokio::test]
    async fn the_responder_follows_changes() {
        let spec = spec();
        let responder = SsdpResponder::start(spec, "http://127.0.0.1:9/a.xml".into())
            .await
            .unwrap();
        responder.set_location("http://127.0.0.1:9/b.xml");
        responder.set_server(None);
        responder.set_max_age(60);
        let answers = ask(&responder, "upnp:rootdevice").await;
        assert_eq!(answers.len(), 1);
        assert!(answers[0].contains("LOCATION: http://127.0.0.1:9/b.xml\r\n"));
        assert!(answers[0].contains("max-age=60"));
        assert!(!answers[0].contains("SERVER"));
    }

    #[tokio::test]
    async fn answers_can_be_delayed_up_to_mx() {
        let responder = SsdpResponder::start(spec(), "http://127.0.0.1:9/d.xml".into())
            .await
            .unwrap();
        responder.set_max_delay(Duration::from_millis(150));
        let started = std::time::Instant::now();
        let answers = ask(&responder, "upnp:rootdevice").await;
        assert_eq!(answers.len(), 1);
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[tokio::test]
    async fn notifications_reach_the_target() {
        let spec = spec();
        let responder = SsdpResponder::start(spec.clone(), "http://127.0.0.1:9/d.xml".into())
            .await
            .unwrap();
        let listener = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        responder
            .notify(listener.local_addr().unwrap(), Notification::Alive)
            .await
            .unwrap();
        responder
            .notify(listener.local_addr().unwrap(), Notification::ByeBye)
            .await
            .unwrap();
        let expected = announcements(&spec).len();
        let mut alive = 0;
        let mut bye = 0;
        let mut buffer = [0u8; 2048];
        for _ in 0..expected * 2 {
            let (length, _) =
                tokio::time::timeout(Duration::from_secs(2), listener.recv_from(&mut buffer))
                    .await
                    .unwrap()
                    .unwrap();
            let text = String::from_utf8_lossy(&buffer[..length]);
            if text.contains("ssdp:alive") {
                alive += 1;
            } else if text.contains("ssdp:byebye") {
                bye += 1;
            }
        }
        assert_eq!((alive, bye), (expected, expected));
    }
}
