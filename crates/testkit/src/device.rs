//! [`FakeDevice`]: a fake UPnP device on loopback.

use std::io;
use std::net::SocketAddr;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::http::{HttpBehavior, HttpServer, RecordedRequest};
use crate::ssdp::{Notification, SsdpResponder};
use crate::xml::DeviceSpec;

/// A fake UPnP device: an SSDP responder and an HTTP server on `127.0.0.1`, each on a random
/// port. Dropping it stops both.
///
/// Searches are sent to [`ssdp_addr`](FakeDevice::ssdp_addr) by unicast, which is what the
/// hidden `Tuning` target of `streamer-core` is for, so no multicast is needed.
pub struct FakeDevice {
    spec: DeviceSpec,
    http: HttpServer,
    ssdp: SsdpResponder,
    path: Mutex<String>,
}

impl FakeDevice {
    /// Starts a device.
    pub async fn start(spec: DeviceSpec) -> io::Result<FakeDevice> {
        let http = HttpServer::start(&spec).await?;
        let location = format!("http://{}{}", http.addr(), spec.description_path);
        let ssdp = SsdpResponder::start(spec.clone(), location).await?;
        FakeDevice::assemble(spec, http, ssdp)
    }

    /// Starts a device with the HTTP server on `http_bind` and SSDP on sockets the caller
    /// prepared (see [`SsdpResponder::start_with`]).
    pub async fn start_with(
        spec: DeviceSpec,
        http_bind: SocketAddr,
        socket: tokio::net::UdpSocket,
        notifier: Option<tokio::net::UdpSocket>,
    ) -> io::Result<FakeDevice> {
        let http = HttpServer::start_on(&spec, http_bind).await?;
        let location = format!("http://{}{}", http.addr(), spec.description_path);
        let ssdp = SsdpResponder::start_with(spec.clone(), location, socket, notifier)?;
        FakeDevice::assemble(spec, http, ssdp)
    }

    fn assemble(spec: DeviceSpec, http: HttpServer, ssdp: SsdpResponder) -> io::Result<FakeDevice> {
        let path = Mutex::new(spec.description_path.clone());
        Ok(FakeDevice {
            spec,
            http,
            ssdp,
            path,
        })
    }

    fn path(&self) -> MutexGuard<'_, String> {
        self.path.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The spec this device was started with.
    pub fn spec(&self) -> &DeviceSpec {
        &self.spec
    }

    /// The uuids of the root and all embedded devices, root first.
    pub fn uuids(&self) -> Vec<String> {
        self.spec.uuids()
    }

    /// The UDP address to send searches to.
    pub fn ssdp_addr(&self) -> SocketAddr {
        self.ssdp.addr()
    }

    /// The address of the HTTP server.
    pub fn http_addr(&self) -> SocketAddr {
        self.http.addr()
    }

    /// The URL of the description document, as announced.
    pub fn location(&self) -> String {
        format!("http://{}{}", self.http.addr(), self.path())
    }

    /// The description document as currently served is `spec.xml(...)` unless replaced; this
    /// returns the original rendering for this device's address.
    pub fn description(&self) -> String {
        self.spec.xml(&self.http.addr().to_string())
    }

    /// Everything the HTTP server received, in order.
    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.http.requests()
    }

    /// Forgets the recorded HTTP requests.
    pub fn clear_requests(&self) {
        self.http.clear_requests();
    }

    /// The highest number of simultaneous HTTP connections seen.
    pub fn max_concurrent(&self) -> usize {
        self.http.max_concurrent()
    }

    /// The number of HTTP connections open right now.
    pub fn active_connections(&self) -> usize {
        self.http.active()
    }

    /// Body bytes the HTTP server has written.
    pub fn bytes_sent(&self) -> u64 {
        self.http.bytes_sent()
    }

    /// The searches received over SSDP so far, with their senders.
    pub fn searches_from(&self) -> Vec<(SocketAddr, String)> {
        self.ssdp.searches_from()
    }

    /// Sends the `NOTIFY` packets for this device to `to`, `kind` selecting alive or byebye.
    pub async fn announce(&self, to: SocketAddr, kind: Notification) -> io::Result<()> {
        self.ssdp.notify(to, kind).await
    }

    /// The search targets received over SSDP so far.
    pub fn searches(&self) -> Vec<String> {
        self.ssdp.searches()
    }

    /// Sets how the description document is answered.
    pub fn set_behavior(&self, behavior: HttpBehavior) {
        self.http.set_behavior(behavior);
    }

    /// Replaces the served description document.
    pub fn set_description(&self, xml: &str) {
        self.http.set_description(xml.to_string());
    }

    /// Moves the description to another path. The old path answers `404` and the SSDP answers
    /// and announcements carry the new `LOCATION`.
    pub fn set_location_path(&self, path: &str) {
        self.http.set_description_path(path);
        *self.path() = path.to_string();
        self.ssdp.set_location(&self.location());
    }

    /// Sets the SSDP `SERVER` header, or removes it with `None` (some devices send none).
    pub fn set_ssdp_server_header(&self, server: Option<&str>) {
        self.ssdp.set_server(server);
    }

    /// Sets the `max-age` announced over SSDP.
    pub fn set_max_age(&self, secs: u64) {
        self.ssdp.set_max_age(secs);
    }

    /// Delays SSDP answers by a random time of up to this long (capped by the request's `MX`).
    pub fn set_ssdp_max_delay(&self, delay: Duration) {
        self.ssdp.set_max_delay(delay);
    }

    /// Sends `ssdp:alive` notifications for everything this device announces to `to`.
    pub async fn announce_alive(&self, to: SocketAddr) -> io::Result<()> {
        self.ssdp.notify(to, Notification::Alive).await
    }

    /// Sends `ssdp:byebye` notifications for everything this device announces to `to`.
    pub async fn announce_byebye(&self, to: SocketAddr) -> io::Result<()> {
        self.ssdp.notify(to, Notification::ByeBye).await
    }

    /// Switches the device off: both sockets are closed.
    pub async fn stop(self) {
        self.http.stop().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::Preset;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpStream, UdpSocket};

    async fn get(addr: SocketAddr, path: &str) -> (u16, String) {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        stream
            .write_all(
                format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").as_bytes(),
            )
            .await
            .unwrap();
        let mut raw = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(3), stream.read_to_end(&mut raw)).await;
        let text = String::from_utf8_lossy(&raw).into_owned();
        let status = text.split_whitespace().nth(1).unwrap().parse().unwrap();
        let body = text
            .split_once("\r\n\r\n")
            .map(|(_, b)| b.to_string())
            .unwrap_or_default();
        (status, body)
    }

    async fn search(device: &FakeDevice, st: &str) -> Vec<String> {
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let request = format!(
            "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: {st}\r\n\r\n"
        );
        client
            .send_to(request.as_bytes(), device.ssdp_addr())
            .await
            .unwrap();
        let mut answers = Vec::new();
        let mut buffer = [0u8; 2048];
        while let Ok(Ok((n, _))) =
            tokio::time::timeout(Duration::from_millis(300), client.recv_from(&mut buffer)).await
        {
            answers.push(String::from_utf8_lossy(&buffer[..n]).into_owned());
        }
        answers
    }

    #[tokio::test]
    async fn a_search_finds_the_device_and_its_location_serves_the_description() {
        let device = FakeDevice::start(Preset::BoxWithEmbedded.build("Test Room"))
            .await
            .unwrap();
        let answers = search(&device, "urn:schemas-upnp-org:device:MediaRenderer:1").await;
        assert_eq!(answers.len(), 1);
        let location = format!("LOCATION: {}\r\n", device.location());
        assert!(answers[0].contains(&location), "{}", answers[0]);
        // the renderer's own uuid (an embedded device), not the root's
        let renderer = &device.spec().root.children[0].uuid;
        assert!(answers[0].contains(&format!("USN: uuid:{renderer}::")));

        let (status, body) = get(device.http_addr(), device.spec().description_path.as_str()).await;
        assert_eq!(status, 200);
        assert_eq!(body, device.description());
        assert!(body.contains(&format!("<UDN>uuid:{renderer}</UDN>")));
        assert_eq!(device.requests().len(), 1);
        assert_eq!(device.requests()[0].path, device.spec().description_path);
        assert_eq!(
            device.searches(),
            ["urn:schemas-upnp-org:device:MediaRenderer:1"]
        );
    }

    #[tokio::test]
    async fn moving_the_location_changes_both_sides() {
        let device = FakeDevice::start(Preset::RendererFlat.build("Test Room"))
            .await
            .unwrap();
        let old_path = device.spec().description_path.clone();
        device.set_location_path("/moved.xml");
        assert!(device.location().ends_with("/moved.xml"));
        let answers = search(&device, "upnp:rootdevice").await;
        assert!(answers[0].contains(&format!("LOCATION: {}\r\n", device.location())));
        assert_eq!(get(device.http_addr(), &old_path).await.0, 404);
        assert_eq!(get(device.http_addr(), "/moved.xml").await.0, 200);
    }

    #[tokio::test]
    async fn the_description_and_ssdp_details_can_be_changed() {
        let device = FakeDevice::start(Preset::RendererFlat.build("Test Room"))
            .await
            .unwrap();
        let renamed = device.description().replace("Test Room", "Kitchen");
        device.set_description(&renamed);
        let (_, body) = get(device.http_addr(), &device.spec().description_path).await;
        assert!(body.contains("<friendlyName>Kitchen</friendlyName>"));

        device.set_ssdp_server_header(None);
        device.set_max_age(30);
        let answers = search(&device, "upnp:rootdevice").await;
        assert!(!answers[0].contains("SERVER"));
        assert!(answers[0].contains("max-age=30"));
    }

    #[tokio::test]
    async fn announcements_and_goodbyes_are_sent_to_the_given_address() {
        let device = FakeDevice::start(Preset::MediaServer.build("Test Room"))
            .await
            .unwrap();
        let listener = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        device
            .announce_alive(listener.local_addr().unwrap())
            .await
            .unwrap();
        device
            .announce_byebye(listener.local_addr().unwrap())
            .await
            .unwrap();
        let expected = crate::ssdp::announcements(device.spec()).len() * 2;
        let mut texts = Vec::new();
        let mut buffer = [0u8; 2048];
        for _ in 0..expected {
            let (n, _) =
                tokio::time::timeout(Duration::from_secs(2), listener.recv_from(&mut buffer))
                    .await
                    .unwrap()
                    .unwrap();
            texts.push(String::from_utf8_lossy(&buffer[..n]).into_owned());
        }
        assert_eq!(
            texts.iter().filter(|t| t.contains("ssdp:alive")).count(),
            expected / 2
        );
        assert_eq!(
            texts.iter().filter(|t| t.contains("ssdp:byebye")).count(),
            expected / 2
        );
        assert!(
            texts
                .iter()
                .filter(|t| t.contains("ssdp:alive"))
                .all(|t| t.contains(&device.location()))
        );
    }

    #[tokio::test]
    async fn behaviors_and_counters_are_reachable_through_the_device() {
        let device = FakeDevice::start(Preset::RendererFlat.build("Test Room"))
            .await
            .unwrap();
        device.set_behavior(HttpBehavior::Status(500));
        assert_eq!(
            get(device.http_addr(), &device.spec().description_path)
                .await
                .0,
            500
        );
        device.clear_requests();
        assert!(device.requests().is_empty());
        assert!(device.max_concurrent() >= 1);
    }

    #[tokio::test]
    async fn stopping_switches_the_device_off() {
        let device = FakeDevice::start(Preset::RendererFlat.build("Test Room"))
            .await
            .unwrap();
        let http = device.http_addr();
        device.stop().await;
        assert!(TcpStream::connect(http).await.is_err());
    }

    #[tokio::test]
    async fn two_devices_do_not_interfere() {
        let a = FakeDevice::start(Preset::RendererFlat.build("A"))
            .await
            .unwrap();
        let b = FakeDevice::start(Preset::RendererFlat.build("B"))
            .await
            .unwrap();
        assert_ne!(a.http_addr(), b.http_addr());
        assert_ne!(a.ssdp_addr(), b.ssdp_addr());
        assert_ne!(a.uuids(), b.uuids());
        a.set_behavior(HttpBehavior::Status(404));
        assert_eq!(get(b.http_addr(), &b.spec().description_path).await.0, 200);
        assert!(a.requests().is_empty() && b.requests().len() == 1);
    }
}
