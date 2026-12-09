//! Finding a renderer again from the address of its description, without a search: what the
//! saved configuration is used for.
#![allow(clippy::unwrap_used)] // an integration test fails by panicking

use std::time::Duration;

use streamer_core::renderer::{FetchRendererError, fetch_renderer};
use streamer_testkit::device::FakeDevice;
use streamer_testkit::presets::Preset;

const WAIT: Duration = Duration::from_secs(2);

async fn device(preset: Preset, name: &str) -> FakeDevice {
    FakeDevice::start(preset.build(name)).await.unwrap()
}

#[tokio::test]
async fn a_renderer_is_found_from_its_description_address_and_uuid() {
    let device = device(Preset::RendererFlat, "Living Room").await;
    let uuid = device.uuids()[0].clone();
    let renderer = fetch_renderer(&device.location(), &uuid, WAIT)
        .await
        .unwrap();
    assert_eq!(renderer.name, "Living Room");
    assert_eq!(renderer.uuid, uuid);
    assert_eq!(renderer.address, "127.0.0.1");
    assert_eq!(renderer.location, device.location());
    assert!(renderer.volume.is_some());
}

#[tokio::test]
async fn the_renderer_inside_a_box_is_found_by_its_uuid() {
    let device = device(Preset::BoxWithEmbedded, "Kitchen").await;
    // each uuid of the box that has a renderer finds that renderer, and no other
    let mut found = 0;
    for uuid in device.uuids() {
        if let Ok(renderer) = fetch_renderer(&device.location(), &uuid, WAIT).await {
            assert_eq!(renderer.uuid, uuid);
            found += 1;
        }
    }
    assert!(found >= 1, "the box has a renderer");
}

#[tokio::test]
async fn another_device_at_the_address_is_not_taken_for_the_renderer() {
    // the address that was saved now belongs to another device (the router gave it away)
    let device = device(Preset::RendererFlat, "Bedroom").await;
    let result = fetch_renderer(&device.location(), "uuid-of-another-device", WAIT).await;
    assert_eq!(result.unwrap_err(), FetchRendererError::Other);
}

#[tokio::test]
async fn a_device_that_is_not_there_is_unreachable() {
    // nothing listens on this port
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let result = fetch_renderer(
        &format!("http://127.0.0.1:{port}/desc.xml"),
        "x",
        Duration::from_millis(500),
    )
    .await;
    assert_eq!(result.unwrap_err(), FetchRendererError::Unreachable);
}

#[tokio::test]
async fn an_address_that_is_not_a_plain_ipv4_address_is_refused_at_once() {
    for location in [
        "not a url",
        "http://example.com/desc.xml",
        "http://[::1]:80/d.xml",
        "file:///etc/passwd",
    ] {
        let result = fetch_renderer(location, "x", WAIT).await;
        assert!(
            matches!(result, Err(FetchRendererError::BadAddress(_))),
            "{location}: {result:?}"
        );
    }
}
