//! Tests of the description fetcher against the testkit's fake device: each HTTP behavior of
//! the fake server, the size and time limits, and the rules that apply before any connection.
#![allow(clippy::unwrap_used)] // an integration test fails by panicking

use std::time::{Duration, Instant};

use streamer_core::upnp::http::{HttpClient, RequestOptions};
use streamer_core::upnp::{DescriptionClient, DescriptionError, FetchConfig};
use streamer_testkit::device::FakeDevice;
use streamer_testkit::http::HttpBehavior;
use streamer_testkit::presets::Preset;

const LOOPBACK: &str = "127.0.0.1";

fn config() -> FetchConfig {
    FetchConfig {
        connect_timeout: Duration::from_secs(1),
        total_timeout: Duration::from_secs(2),
        ..FetchConfig::default()
    }
}

async fn device(preset: Preset) -> FakeDevice {
    FakeDevice::start(preset.build("Living Room"))
        .await
        .unwrap()
}

async fn fetch(
    device: &FakeDevice,
    config: FetchConfig,
) -> Result<streamer_core::upnp::DeviceDescription, DescriptionError> {
    DescriptionClient::new(config)
        .unwrap()
        .fetch(&device.location(), LOOPBACK)
        .await
}

#[tokio::test]
async fn a_good_document_is_fetched_and_parsed() {
    let device = device(Preset::BoxWithEmbedded).await;
    let description = fetch(&device, config()).await.unwrap();
    assert_eq!(description.location, device.location());
    let uuids: Vec<&str> = description
        .nodes()
        .iter()
        .map(|n| n.uuid.as_str())
        .collect();
    assert_eq!(uuids, device.uuids());
    // exactly one request, with the headers we promise
    let requests = device.requests();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.method, "GET");
    assert_eq!(request.header("connection"), Some("close"));
    assert_eq!(
        request.header("user-agent"),
        Some(streamer_core::ssdp::message::default_user_agent().as_str())
    );
    assert!(request.header("accept").is_some_and(|a| a.contains("xml")));
    assert!(request.header("cookie").is_none());
}

#[tokio::test]
async fn statuses_other_than_200_are_errors() {
    let device = device(Preset::RendererFlat).await;
    for code in [404u16, 500, 503, 204, 401] {
        device.set_behavior(HttpBehavior::Status(code));
        assert_eq!(
            fetch(&device, config()).await.unwrap_err(),
            DescriptionError::Status(code)
        );
    }
}

#[tokio::test]
async fn redirects_are_not_followed_even_on_the_same_host() {
    let device = device(Preset::RendererFlat).await;
    device.set_behavior(HttpBehavior::Redirect(format!(
        "{}?again",
        device.location()
    )));
    assert_eq!(
        fetch(&device, config()).await.unwrap_err(),
        DescriptionError::Redirect
    );
    assert_eq!(device.requests().len(), 1, "no second request");
}

#[tokio::test]
async fn chunked_bodies_and_any_content_type_work() {
    let device = device(Preset::RendererFlat).await;
    device.set_behavior(HttpBehavior::Chunked);
    assert!(fetch(&device, config()).await.is_ok());
    device.set_behavior(HttpBehavior::WrongContentType);
    assert!(fetch(&device, config()).await.is_ok());
}

#[tokio::test]
async fn a_body_over_the_limit_is_aborted_early_with_and_without_content_length() {
    for content_length in [true, false] {
        let device = device(Preset::RendererFlat).await;
        device.set_behavior(HttpBehavior::Huge {
            bytes: 200 * 1024 * 1024,
            content_length,
        });
        let started = Instant::now();
        let error = fetch(&device, config()).await.unwrap_err();
        assert_eq!(
            error,
            DescriptionError::TooLarge,
            "content_length={content_length}"
        );
        assert!(started.elapsed() < Duration::from_secs(2));
        tokio::time::sleep(Duration::from_millis(300)).await;
        let sent = device.bytes_sent();
        assert!(
            sent < 50 * 1024 * 1024,
            "the client must stop reading, the server sent {sent}"
        );
    }
}

#[tokio::test]
async fn a_smaller_configured_limit_applies() {
    let device = device(Preset::RendererFlat).await;
    let small = FetchConfig {
        max_body_bytes: 200,
        ..config()
    };
    assert_eq!(
        fetch(&device, small).await.unwrap_err(),
        DescriptionError::TooLarge
    );
    // and a larger one is capped at what the parser accepts
    device.set_behavior(HttpBehavior::Huge {
        bytes: 2 * 1024 * 1024,
        content_length: true,
    });
    let large = FetchConfig {
        max_body_bytes: 100 * 1024 * 1024,
        ..config()
    };
    assert_eq!(
        fetch(&device, large).await.unwrap_err(),
        DescriptionError::TooLarge
    );
}

#[tokio::test]
async fn a_server_that_never_answers_times_out() {
    let device = device(Preset::RendererFlat).await;
    device.set_behavior(HttpBehavior::Hang);
    let quick = FetchConfig {
        total_timeout: Duration::from_millis(400),
        ..config()
    };
    let started = Instant::now();
    assert_eq!(
        fetch(&device, quick).await.unwrap_err(),
        DescriptionError::Timeout
    );
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[tokio::test]
async fn a_server_that_trickles_bytes_hits_the_total_timeout() {
    let device = device(Preset::RendererFlat).await;
    device.set_behavior(HttpBehavior::Trickle {
        bytes_per_chunk: 16,
        interval: Duration::from_millis(100),
    });
    let quick = FetchConfig {
        total_timeout: Duration::from_millis(500),
        ..config()
    };
    let started = Instant::now();
    assert_eq!(
        fetch(&device, quick).await.unwrap_err(),
        DescriptionError::Timeout
    );
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[tokio::test]
async fn a_slow_but_in_time_answer_works() {
    let device = device(Preset::RendererFlat).await;
    device.set_behavior(HttpBehavior::Delay(Duration::from_millis(300)));
    assert!(fetch(&device, config()).await.is_ok());
}

#[tokio::test]
async fn a_closed_connection_in_the_middle_is_an_error() {
    let device = device(Preset::RendererFlat).await;
    device.set_behavior(HttpBehavior::CloseEarly);
    let error = fetch(&device, config()).await.unwrap_err();
    assert!(matches!(error, DescriptionError::Http(_)), "{error:?}");
}

#[tokio::test]
async fn connection_refused() {
    let device = device(Preset::RendererFlat).await;
    let location = device.location();
    device.stop().await;
    let error = DescriptionClient::new(config())
        .unwrap()
        .fetch(&location, LOOPBACK)
        .await
        .unwrap_err();
    // Nothing listens any more, so the fetch must fail, and soon. How the operating system says
    // so differs: Linux and macOS refuse at once (a connect error, or a reset if the connection
    // was already half open), while Windows keeps retrying a closed port for about two seconds,
    // so the connect timeout is what ends it there.
    assert!(
        matches!(
            error,
            DescriptionError::Connect(_) | DescriptionError::Timeout | DescriptionError::Http(_)
        ),
        "{error:?}"
    );
}

#[tokio::test]
async fn the_location_is_checked_before_any_connection() {
    let device = device(Preset::RendererFlat).await;
    let client = DescriptionClient::new(config()).unwrap();
    // the device is right there, but the packet is said to come from somewhere else
    let error = client
        .fetch(&device.location(), "192.0.2.77")
        .await
        .unwrap_err();
    assert_eq!(error, DescriptionError::HostNotAllowed);
    // hostname, https and credentials
    let port = device.http_addr().port();
    for location in [
        format!("http://localhost:{port}/description.xml"),
        format!("http://user:pw@127.0.0.1:{port}/description.xml"),
    ] {
        assert_eq!(
            client.fetch(&location, LOOPBACK).await.unwrap_err(),
            DescriptionError::HostNotAllowed,
            "{location}"
        );
    }
    assert_eq!(
        client
            .fetch(&format!("https://127.0.0.1:{port}/d.xml"), LOOPBACK)
            .await
            .unwrap_err(),
        DescriptionError::UnsupportedScheme
    );
    assert!(
        device.requests().is_empty(),
        "nothing may have reached the device"
    );
}

#[tokio::test]
async fn the_mismatch_override_allows_local_hosts_only() {
    let device = device(Preset::RendererFlat).await;
    let allow = FetchConfig {
        allow_location_host_mismatch: true,
        ..config()
    };
    let client = DescriptionClient::new(allow).unwrap();
    // loopback is local, so the announced sender can differ
    assert!(client.fetch(&device.location(), "192.0.2.77").await.is_ok());
    // a public host is never allowed (and nothing is sent to it)
    let error = client
        .fetch("http://8.8.8.8/d.xml", "192.0.2.77")
        .await
        .unwrap_err();
    assert_eq!(error, DescriptionError::HostNotAllowed);
}

#[tokio::test]
async fn at_most_the_configured_number_of_fetches_run_at_once() {
    let device = device(Preset::RendererFlat).await;
    device.set_behavior(HttpBehavior::Delay(Duration::from_millis(150)));
    let client = DescriptionClient::new(config()).unwrap();
    let location = device.location();
    let tasks: Vec<_> = (0..12)
        .map(|_| {
            let client = client.clone();
            let location = location.clone();
            tokio::spawn(async move { client.fetch(&location, LOOPBACK).await })
        })
        .collect();
    for task in tasks {
        task.await.unwrap().unwrap();
    }
    assert_eq!(device.requests().len(), 12);
    let peak = device.max_concurrent();
    assert!(peak <= 4, "at most 4 at once, saw {peak}");
    assert!(peak >= 2, "the fetches should overlap, saw {peak}");
}

#[tokio::test]
async fn zero_concurrency_is_treated_as_one() {
    let device = device(Preset::RendererFlat).await;
    let client = DescriptionClient::new(FetchConfig {
        max_concurrent: 0,
        ..config()
    })
    .unwrap();
    assert!(client.fetch(&device.location(), LOOPBACK).await.is_ok());
}

#[tokio::test]
async fn a_hung_server_does_not_delay_another_device() {
    let hung = device(Preset::RendererFlat).await;
    hung.set_behavior(HttpBehavior::Hang);
    let fine = device(Preset::MediaServer).await;
    let client = DescriptionClient::new(config()).unwrap();
    let slow = {
        let client = client.clone();
        let location = hung.location();
        tokio::spawn(async move { client.fetch(&location, LOOPBACK).await })
    };
    let started = Instant::now();
    assert!(client.fetch(&fine.location(), LOOPBACK).await.is_ok());
    assert!(started.elapsed() < Duration::from_millis(500));
    assert_eq!(slow.await.unwrap().unwrap_err(), DescriptionError::Timeout);
}

#[tokio::test]
async fn hostile_documents_come_back_as_errors() {
    for (preset, expected) in [
        (Preset::HostileHuge, DescriptionError::TooLarge),
        (Preset::HostileDeep, DescriptionError::TooComplex),
        (Preset::HostileMany, DescriptionError::TooComplex),
    ] {
        let device = device(preset).await;
        assert_eq!(
            fetch(&device, config()).await.unwrap_err(),
            expected,
            "{}",
            preset.name()
        );
    }
    let device = device(Preset::HostileDtd).await;
    assert!(matches!(
        fetch(&device, config()).await.unwrap_err(),
        DescriptionError::InvalidXml(_)
    ));
}

fn options() -> RequestOptions {
    RequestOptions {
        total_timeout: Duration::from_secs(2),
        max_body_bytes: 1024 * 1024,
        read_error_bodies: false,
    }
}

#[tokio::test]
async fn custom_methods_and_bodies_reach_the_device_unchanged() {
    let device = device(Preset::RendererFlat).await;
    let url = url::Url::parse(&format!("http://{}/echo", device.http_addr())).unwrap();
    let client = HttpClient::new(Duration::from_secs(1));
    let body = "<a>&amp; \u{e9}</a>".as_bytes().to_vec();
    for method in ["SUBSCRIBE", "UNSUBSCRIBE", "POST", "NOTIFY"] {
        let response = client
            .request(
                method,
                &url,
                &[
                    ("callback", "<http://127.0.0.1:1/cb>"),
                    ("nt", "upnp:event"),
                    ("content-type", "text/xml"),
                ],
                body.clone(),
                &options(),
            )
            .await
            .unwrap();
        assert_eq!(response.status, 200, "{method}");
    }
    let seen = device.requests();
    let methods: Vec<&str> = seen.iter().map(|r| r.method.as_str()).collect();
    assert_eq!(methods, ["SUBSCRIBE", "UNSUBSCRIBE", "POST", "NOTIFY"]);
    for request in &seen {
        assert_eq!(request.path, "/echo");
        assert_eq!(request.body, body);
        assert_eq!(request.header("callback"), Some("<http://127.0.0.1:1/cb>"));
        assert_eq!(request.header("nt"), Some("upnp:event"));
    }
    // an invalid method is refused locally
    assert!(matches!(
        client
            .request("BAD METHOD", &url, &[], Vec::new(), &options())
            .await,
        Err(DescriptionError::Http(_))
    ));
}

#[tokio::test]
async fn error_bodies_are_read_only_when_asked() {
    let device = device(Preset::RendererFlat).await;
    let url = url::Url::parse(&format!("http://{}/nowhere", device.http_addr())).unwrap();
    let client = HttpClient::new(Duration::from_secs(1));
    let quiet = client
        .request("GET", &url, &[], Vec::new(), &options())
        .await
        .unwrap();
    assert_eq!(quiet.status, 404);
    assert!(quiet.body.is_empty());
    let loud = RequestOptions {
        read_error_bodies: true,
        ..options()
    };
    let response = client
        .request("GET", &url, &[], Vec::new(), &loud)
        .await
        .unwrap();
    assert_eq!(response.status, 404);
    assert!(!response.body.is_empty());
    assert!(response.header("SERVER").is_some());
}

/// `HTTP_PROXY` and friends must be ignored. The environment variable is set for a child
/// process, so that tests running in parallel here are not affected.
#[test]
fn proxy_variables_are_ignored() {
    if std::env::var_os("FETCH_PROXY_CHILD").is_some() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let device = device(Preset::RendererFlat).await;
            fetch(&device, config())
                .await
                .expect("the proxy variable must be ignored");
            assert_eq!(
                device.requests().len(),
                1,
                "the request went to the device itself"
            );
        });
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "proxy_variables_are_ignored", "--nocapture"])
        .env("FETCH_PROXY_CHILD", "1")
        .env("HTTP_PROXY", "http://127.0.0.1:9")
        .env("http_proxy", "http://127.0.0.1:9")
        .env("ALL_PROXY", "http://127.0.0.1:9")
        .env_remove("NO_PROXY")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
