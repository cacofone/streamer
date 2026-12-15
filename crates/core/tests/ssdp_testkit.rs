//! Our SSDP discovery against the fake UPnP devices of the testkit.
//!
//! The testkit builds its packets independently of this crate, so these tests check that our
//! discovery understands what a different implementation of the protocol sends.
#![allow(clippy::unwrap_used)] // an integration test fails by panicking

use std::time::Duration;

use streamer_core::ssdp::discovery::{Tuning, discover_once_tuned};
use streamer_core::ssdp::search::Timings;
use streamer_core::ssdp::{DeviceKind, DiscoveryConfig, SearchTarget};
use streamer_testkit::{FakeDevice, Preset};

fn config() -> DiscoveryConfig {
    DiscoveryConfig {
        targets: vec![SearchTarget::MediaServer, SearchTarget::MediaRenderer],
        mx_secs: 1,
        search_repeat: 1,
        search_interval_secs: 0,
        listen: false,
        interface_rescan_secs: 0,
        interfaces: Some(vec!["127.0.0.1".to_string()]),
        max_devices: 16,
    }
}

fn tuning(device: &FakeDevice) -> Tuning {
    let gap = (Duration::from_millis(1), Duration::from_millis(3));
    Tuning {
        target: device.ssdp_addr(),
        timings: Timings {
            repeat_gap: gap,
            target_gap: gap,
        },
        listen: true,
    }
}

#[tokio::test]
async fn the_embedded_devices_of_a_box_are_found_not_its_root() {
    let device = FakeDevice::start(Preset::BoxWithEmbedded.build("Test Room"))
        .await
        .unwrap();
    let found = discover_once_tuned(config(), Duration::from_millis(800), tuning(&device))
        .await
        .unwrap();

    let spec = device.spec();
    let renderer = spec
        .root
        .children
        .iter()
        .find(|n| n.device_type.contains("MediaRenderer"))
        .unwrap();
    let server = spec
        .root
        .children
        .iter()
        .find(|n| n.device_type.contains("MediaServer"))
        .unwrap();
    assert_eq!(found.len(), 2, "{found:?}");
    for device_found in &found {
        assert_eq!(device_found.location, device.location());
        assert_eq!(device_found.address, "127.0.0.1");
        assert_ne!(
            device_found.uuid, spec.root.uuid,
            "the root device is not a media device"
        );
    }
    let kind_of = |uuid: &str| found.iter().find(|d| d.uuid == uuid).map(|d| d.kind);
    assert_eq!(kind_of(&renderer.uuid), Some(DeviceKind::MediaRenderer));
    assert_eq!(kind_of(&server.uuid), Some(DeviceKind::MediaServer));

    // both targets were searched for
    let searches = device.searches();
    assert!(searches.iter().any(|s| s.ends_with("MediaServer:1")));
    assert!(searches.iter().any(|s| s.ends_with("MediaRenderer:1")));
}

#[tokio::test]
async fn a_flat_renderer_and_a_media_server_are_found_with_their_server_headers() {
    let renderer = FakeDevice::start(Preset::RendererFlat.build("Speaker"))
        .await
        .unwrap();
    let found = discover_once_tuned(config(), Duration::from_millis(800), tuning(&renderer))
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, DeviceKind::MediaRenderer);
    assert_eq!(found[0].uuid, renderer.uuids()[0]);
    assert_eq!(found[0].server.as_deref(), Some("Linux"));

    let server = FakeDevice::start(Preset::MediaServer.build("Library"))
        .await
        .unwrap();
    let found = discover_once_tuned(config(), Duration::from_millis(800), tuning(&server))
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, DeviceKind::MediaServer);
}

#[tokio::test]
async fn a_device_that_sends_no_server_header_is_still_found() {
    // Some devices answer searches without a SERVER header. A stricter implementation drops them.
    let device = FakeDevice::start(Preset::RendererFlat.build("Speaker"))
        .await
        .unwrap();
    device.set_ssdp_server_header(None);
    let found = discover_once_tuned(config(), Duration::from_millis(800), tuning(&device))
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].server, None);
}

#[tokio::test]
async fn a_zone_player_style_device_exposes_its_embedded_server_and_renderer() {
    // The root is a ZonePlayer; the media server and renderer are embedded devices.
    let device = FakeDevice::start(Preset::ZoneplayerStyle.build("Room"))
        .await
        .unwrap();
    let found = discover_once_tuned(config(), Duration::from_millis(800), tuning(&device))
        .await
        .unwrap();
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found
            .iter()
            .all(|d| d.location.ends_with("/xml/device_description.xml"))
    );
}

#[tokio::test]
async fn a_moved_location_is_followed() {
    let device = FakeDevice::start(Preset::RendererFlat.build("Speaker"))
        .await
        .unwrap();
    device.set_location_path("/other/place.xml");
    let found = discover_once_tuned(config(), Duration::from_millis(800), tuning(&device))
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert!(found[0].location.ends_with("/other/place.xml"));
}
