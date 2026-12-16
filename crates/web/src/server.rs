//! The HTTP side: the page, what it shows (as JSON, and as a stream of changes), and what it asks
//! for, which goes to the player's loop as a [`Request`].

use std::convert::Infallible;
use std::path::PathBuf;

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodRouter, get, post};
use futures_util::Stream;
use minijinja::value::Serde;
use minijinja::{Environment, context};
use serde::Deserialize;
use streamer_core::formats::Playback;
use streamer_core::playlist::{self, Station};
use tokio::sync::{mpsc, watch};
use tower_http::compression::CompressionLayer;

use crate::engine::Request;
use crate::view::{StationRow, View};

const INDEX_HTML: &str = include_str!("../assets/index.html");

/// The stylesheet: the sheets of `assets/css` joined in the order of the cascade by `build.rs`, and in a release build
/// made small.
const ALL_CSS: &str = include_str!(concat!(env!("OUT_DIR"), "/served.css"));
/// The same, joined and not made small: the tests look in it for every sheet.
#[cfg(test)]
const JOINED_CSS: &str = include_str!(concat!(env!("OUT_DIR"), "/all.css"));
/// The script: the files of `assets/js` joined in their order by `build.rs`.
const ALL_JS: &str = include_str!(concat!(env!("OUT_DIR"), "/all.js"));
const LOGO_SVG: &str = include_str!("../assets/logo.svg");
const FAVICON_SVG: &str = include_str!("../assets/favicon.svg");
const FAVICON_ICO: &[u8] = include_bytes!("../assets/favicon.ico");
const APPLE_TOUCH_ICON: &[u8] = include_bytes!("../assets/apple-touch-icon.png");
const ICON_192: &[u8] = include_bytes!("../assets/icon-192.png");
const ICON_512: &[u8] = include_bytes!("../assets/icon-512.png");
const WORDMARK_FONT: &[u8] = include_bytes!("../assets/plus-jakarta-sans-600.woff2");
const MANIFEST: &str = include_str!("../assets/site.webmanifest");

/// The header that every request that changes something carries. A page of another site cannot
/// send it without the browser asking this server first, which it does not answer: so only this
/// page can control the player.
pub(crate) const REQUEST_HEADER: &str = "x-streamer";

/// The header that names the interface (the page) that made a request.
const CLIENT_HEADER: &str = "x-client";

/// The interface that made the request that was handed to the player last: a notice about a press
/// (N1 to N4, N6) is for that interface only (M4).
static LAST_PRESS: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The interface of the last request.
pub(crate) fn last_press() -> Option<String> {
    LAST_PRESS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// What the handlers share.
#[derive(Clone)]
pub(crate) struct Shared {
    pub requests: mpsc::Sender<Request>,
    pub view: watch::Receiver<View>,
    pub stations: watch::Receiver<Vec<Station>>,
    /// The folder with the logos that were fetched beforehand.
    pub logos: PathBuf,
}

/// The routes.
pub(crate) fn router(shared: Shared) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/css/{name}", get(style))
        .route("/js/{name}", get(script))
        .route(
            "/logo.svg",
            get(|| async { page(LOGO_SVG, "image/svg+xml") }),
        )
        .route(
            "/favicon.svg",
            get(|| async { page(FAVICON_SVG, "image/svg+xml") }),
        )
        .route(
            "/plus-jakarta-sans-600.woff2",
            get(|| async { file(WORDMARK_FONT, "font/woff2") }),
        )
        .route(
            "/favicon.ico",
            get(|| async { file(FAVICON_ICO, "image/x-icon") }),
        )
        .route(
            "/apple-touch-icon.png",
            get(|| async { file(APPLE_TOUCH_ICON, "image/png") }),
        )
        .route(
            "/icon-192.png",
            get(|| async { file(ICON_192, "image/png") }),
        )
        .route(
            "/icon-512.png",
            get(|| async { file(ICON_512, "image/png") }),
        )
        .route(
            "/site.webmanifest",
            get(|| async { page(MANIFEST, "application/manifest+json") }),
        )
        .route("/logos/{name}", get(logo))
        .route("/api/state", get(state))
        .route("/api/events", get(events))
        .route("/api/stations", get(stations))
        .route("/api/types", get(types))
        .route("/api/play/{index}", post(play))
        .route("/api/pause", simple(Request::PauseOrResume))
        .route("/api/stop", simple(Request::Stop))
        .route("/api/volume/up", simple(Request::VolumeUp))
        .route("/api/volume/down", simple(Request::VolumeDown))
        .route("/api/mute", simple(Request::ToggleMute))
        .route("/api/check", simple(Request::CheckAll))
        .route("/api/check/{index}", post(check))
        .route("/api/renderers/search", simple(Request::SearchAgain))
        .route("/api/renderers/list", simple(Request::ListRenderers))
        .route("/api/renderers/{index}/playback/{mode}", post(set_playback))
        .route("/api/renderers/{index}/quality/{step}", post(set_quality))
        .route("/api/renderers/{index}/forget", post(forget_format))
        .route("/api/renderers/{index}", post(choose))
        .with_state(shared)
        .layer(CompressionLayer::new().gzip(true))
}

/// A file that is not text: an icon.
fn file(body: &'static [u8], kind: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, kind),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

fn page(body: impl IntoResponse, kind: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, kind),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

/// The page with what it shows now and its script inside it, so the first paint is complete: the browser paints
/// while it waits for a script it must download, and the rows, the player and the featured station would appear after that.
async fn index(State(shared): State<Shared>) -> Response {
    let first = context! { state => Serde(&*shared.view.borrow()), featured => Serde(featured_row(&shared)) };
    match Environment::new().render_str(INDEX_HTML, context! { first, script => ALL_JS }) {
        Ok(html) => page(html, "text/html; charset=utf-8"),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The stylesheet, in one file: the browser makes one request instead of one for each sheet before it can paint. The
/// sheets stay separate files to work on, and `build.rs` joins them.
async fn style(Path(name): Path<String>) -> Response {
    if name == "all.css" {
        return page(ALL_CSS, "text/css; charset=utf-8");
    }
    StatusCode::NOT_FOUND.into_response()
}

/// The script, in one file, like the stylesheet.
async fn script(Path(name): Path<String>) -> Response {
    if name == "all.js" {
        return page(ALL_JS, "text/javascript; charset=utf-8");
    }
    StatusCode::NOT_FOUND.into_response()
}

/// A logo from the folder of logos. Only the names that `streamer_core::logos::file_name` makes are served.
async fn logo(State(shared): State<Shared>, Path(name): Path<String>) -> Response {
    let valid = name.strip_suffix(".jpg").is_some_and(|hash| {
        hash.len() == 16
            && hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    });
    if !valid {
        return StatusCode::NOT_FOUND.into_response();
    }
    // the page shows a logo at about 52 px: the small copy (see scripts/fetch-logos.py) when there is
    // one, else the full-size one. The name is a hash of the address, so a logo never changes under it.
    let small = shared.logos.join("small").join(&name);
    let read = match tokio::fs::read(&small).await {
        Ok(bytes) => Ok(bytes),
        Err(_) => tokio::fs::read(shared.logos.join(&name)).await,
    };
    match read {
        Ok(bytes) => (
            [
                (header::CONTENT_TYPE, "image/jpeg"),
                (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn state(State(shared): State<Shared>) -> Response {
    axum::Json(shared.view.borrow().clone()).into_response()
}

/// What the page shows, each time it changes, as server-sent events.
async fn events(
    State(shared): State<Shared>,
) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    let mut view = shared.view;
    // the first one is what is shown now
    view.mark_changed();
    let stream = futures_util::stream::unfold(view, |mut view| async move {
        view.changed().await.ok()?;
        let json = serde_json::to_string(&*view.borrow_and_update()).unwrap_or_default();
        Some((Ok(SseEvent::default().data(json)), view))
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

#[derive(Deserialize)]
struct Filter {
    #[serde(default)]
    filter: String,
    /// The column to order by (see [`playlist::SortBy::parse`]); none keeps the playlist's order.
    #[serde(default)]
    sort: String,
    /// `desc` for the other way round.
    #[serde(default)]
    dir: String,
    /// The types to show (`Rock,Jazz`): the stations that have any of them; none shows all.
    #[serde(default)]
    types: String,
}

/// The stations whose name contains `filter`, and the station to feature, if there is one: it does not depend on the filter.
async fn stations(State(shared): State<Shared>, Query(query): Query<Filter>) -> Response {
    let stations = shared.stations.borrow();
    let mut indices = playlist::matching(&stations, &query.filter);
    indices = playlist::of_types(&stations, indices, &query.types);
    if let Some(by) = playlist::SortBy::parse(&query.sort) {
        indices = playlist::sorted(&stations, indices, by, query.dir == "desc");
    }
    let rows: Vec<StationRow> = indices
        .into_iter()
        .map(|index| StationRow::of(index, &stations[index]))
        .collect();
    axum::Json(serde_json::json!({ "featured": featured_row(&shared), "stations": rows }))
        .into_response()
}

/// The types that stations have, and how many have each.
async fn types(State(shared): State<Shared>) -> Response {
    let stations = shared.stations.borrow();
    let types: Vec<serde_json::Value> = playlist::type_counts(&stations)
        .into_iter()
        .map(|(name, count)| serde_json::json!({ "name": name, "count": count }))
        .collect();
    axum::Json(types).into_response()
}

fn featured_row(shared: &Shared) -> Option<StationRow> {
    let stations = shared.stations.borrow();
    playlist::featured(&stations).map(|i| StationRow::of(i, &stations[i]))
}

/// The route of a request that needs nothing from the URL.
fn simple(request: Request) -> MethodRouter<Shared> {
    post(move |State(shared): State<Shared>, headers: HeaderMap| send(shared, headers, request))
}

async fn play(
    State(shared): State<Shared>,
    headers: HeaderMap,
    Path(index): Path<usize>,
) -> StatusCode {
    send(shared, headers, Request::Play(index)).await
}

async fn check(
    State(shared): State<Shared>,
    headers: HeaderMap,
    Path(index): Path<usize>,
) -> StatusCode {
    send(shared, headers, Request::Check(index)).await
}

async fn choose(
    State(shared): State<Shared>,
    headers: HeaderMap,
    Path(index): Path<usize>,
) -> StatusCode {
    send(shared, headers, Request::ChooseRenderer(index)).await
}

/// `mode` is `relay` or `direct`.
async fn set_playback(
    State(shared): State<Shared>,
    headers: HeaderMap,
    Path((index, mode)): Path<(usize, String)>,
) -> StatusCode {
    let Some(playback) = Playback::parse(&mode) else {
        return StatusCode::BAD_REQUEST;
    };
    send(shared, headers, Request::SetPlayback(index, playback)).await
}

/// `step` is a place on the ladder of formats, or `auto`.
async fn set_quality(
    State(shared): State<Shared>,
    headers: HeaderMap,
    Path((index, step)): Path<(usize, String)>,
) -> StatusCode {
    let step = match step.as_str() {
        "auto" => None,
        number => match number.parse() {
            Ok(step) => Some(step),
            Err(_) => return StatusCode::BAD_REQUEST,
        },
    };
    send(shared, headers, Request::SetQuality(index, step)).await
}

/// Forgets the format that was found for a speaker.
async fn forget_format(
    State(shared): State<Shared>,
    headers: HeaderMap,
    Path(index): Path<usize>,
) -> StatusCode {
    send(shared, headers, Request::ForgetFormat(index)).await
}

/// Hands a request to the player's loop. What comes of it shows in the state.
async fn send(shared: Shared, headers: HeaderMap, request: Request) -> StatusCode {
    if !headers.contains_key(REQUEST_HEADER) {
        return StatusCode::FORBIDDEN;
    }
    *LAST_PRESS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = headers
        .get(CLIENT_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    match shared.requests.send(request).await {
        Ok(()) => StatusCode::ACCEPTED,
        Err(_) => StatusCode::SERVICE_UNAVAILABLE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request as HttpRequest;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    fn station(name: &str) -> Station {
        Station {
            name: name.to_string(),
            url: format!("http://example.org/{name}"),
            ..Station::default()
        }
    }

    /// The page and its parts agree: it links the joined stylesheet and the joined script, both are served, and
    /// they hold every file of `assets/css` and `assets/js`, the tokens and the state first.
    #[tokio::test]
    async fn the_page_links_every_part_and_each_is_served() {
        let links = |attribute: &str, folder: &str, extension: &str| -> Vec<String> {
            INDEX_HTML
                .split(&format!("{attribute}=\"{folder}/"))
                .skip(1)
                .map(|rest| rest.split(extension).next().unwrap().to_string())
                .collect()
        };
        assert_eq!(links("href", "css", ".css"), ["all"]);
        assert!(INDEX_HTML.contains("<script>{{ script }}</script>"));
        let mut sheets = Vec::new();
        let css = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/css");
        let mut folders = vec![css];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|e| e == "css") {
                    sheets.push(path);
                }
            }
        }
        assert!(!sheets.is_empty());
        for sheet in &sheets {
            let body = std::fs::read_to_string(sheet).unwrap();
            assert!(
                JOINED_CSS.contains(&body),
                "{} is not in all.css",
                sheet.display()
            );
        }
        let tokens = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/css/tokens.css"),
        )
        .unwrap();
        assert!(JOINED_CSS.starts_with(&tokens), "the tokens are not first");
        // what is served is the joined sheet, and in a release build the joined sheet made small
        if cfg!(debug_assertions) {
            assert_eq!(ALL_CSS, JOINED_CSS);
        } else {
            assert!(ALL_CSS.len() < JOINED_CSS.len());
            assert!(
                ALL_CSS.starts_with(":root{"),
                "the small sheet starts with the tokens"
            );
            assert!(ALL_CSS.contains("@property --p"));
        }
        // the script: every file of `assets/js` is in all.js, the state first and the start last
        let js = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/js");
        let mut scripts = Vec::new();
        let mut folders = vec![js.clone()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|e| e == "js") {
                    scripts.push(path);
                }
            }
        }
        assert!(scripts.len() > 1);
        for file in &scripts {
            let body = std::fs::read_to_string(file).unwrap();
            assert!(
                ALL_JS.contains(&body),
                "{} is not in all.js",
                file.display()
            );
        }
        let state = std::fs::read_to_string(js.join("state.js")).unwrap();
        let start = std::fs::read_to_string(js.join("start.js")).unwrap();
        assert!(ALL_JS.starts_with(&state), "the state is not first");
        assert!(ALL_JS.ends_with(&start), "the start is not last");
        let (app, _requests) = app();
        for path in ["/css/all.css", "/js/all.js"] {
            let response = app
                .clone()
                .oneshot(HttpRequest::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{path}");
        }
        let missing = app
            .oneshot(
                HttpRequest::get("/js/nothing.js")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    }

    fn app() -> (Router, mpsc::Receiver<Request>) {
        let (requests, received) = mpsc::channel(8);
        let (_, view) = watch::channel(View::default());
        let (_, stations) =
            watch::channel(vec![station("Jazz"), station("Rock"), station("Jazz Live")]);
        (
            router(Shared {
                requests,
                view,
                stations,
                logos: PathBuf::new(),
            }),
            received,
        )
    }

    async fn body(response: Response) -> String {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[tokio::test]
    async fn the_page_is_served() {
        let (app, _) = app();
        let response = app
            .oneshot(HttpRequest::get("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(body(response).await.contains("<title>"));
    }

    #[tokio::test]
    async fn a_fetched_logo_is_served_and_nothing_else_is() {
        let (app, _) = app();
        for path in [
            "/logos/0123456789abcdef.jpg",
            "/logos/..%2Fsecret",
            "/logos/x.jpg",
        ] {
            let response = app
                .clone()
                .oneshot(HttpRequest::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
        }
    }

    #[tokio::test]
    async fn the_logo_and_the_icon_are_served_as_images() {
        for path in ["/logo.svg", "/favicon.svg"] {
            let (app, _) = app();
            let response = app
                .oneshot(HttpRequest::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            assert_eq!(response.headers()[header::CONTENT_TYPE], "image/svg+xml");
            assert!(body(response).await.contains("id=\"mark\""), "{path}");
        }
    }

    #[tokio::test]
    async fn the_icons_and_the_manifest_are_served() {
        let png = [0x89, b'P', b'N', b'G'];
        for (path, kind, start) in [
            ("/favicon.ico", "image/x-icon", &[0u8, 0, 1, 0][..]),
            ("/apple-touch-icon.png", "image/png", &png[..]),
            ("/icon-192.png", "image/png", &png[..]),
            ("/icon-512.png", "image/png", &png[..]),
            ("/site.webmanifest", "application/manifest+json", &b"{"[..]),
        ] {
            let (app, _) = app();
            let response = app
                .oneshot(HttpRequest::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            assert_eq!(response.headers()[header::CONTENT_TYPE], kind, "{path}");
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            assert!(bytes.starts_with(start), "{path}");
        }
    }

    #[tokio::test]
    async fn the_stations_are_filtered_by_name() {
        let (app, _) = app();
        let response = app
            .oneshot(
                HttpRequest::get("/api/stations?filter=jazz")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let rows =
            serde_json::from_str::<serde_json::Value>(&body(response).await).unwrap()["stations"]
                .clone();
        let names: Vec<&str> = rows
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["Jazz", "Jazz Live"]);
        assert_eq!(rows[1]["index"], 2);
    }

    #[tokio::test]
    async fn the_station_with_the_highest_rate_is_featured() {
        let (requests, _) = mpsc::channel(8);
        let (_, view) = watch::channel(View::default());
        let mut hi = station("Hi");
        hi.description = Some("24-bit/192 kHz | ~5580 kbps".to_string());
        let (_, stations) = watch::channel(vec![station("Plain"), hi]);
        let app = router(Shared {
            requests,
            view,
            stations,
            logos: PathBuf::new(),
        });
        let response = app
            .oneshot(
                HttpRequest::get("/api/stations")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let featured =
            serde_json::from_str::<serde_json::Value>(&body(response).await).unwrap()["featured"]
                .clone();
        assert_eq!(featured["name"], "Hi");
        assert_eq!(featured["hi_res"], true);
    }

    #[tokio::test]
    async fn the_stations_are_ordered_by_a_column_in_either_direction() {
        let (requests, _) = mpsc::channel(8);
        let (_, view) = watch::channel(View::default());
        let mut slow = station("Slow");
        slow.description = Some("16-bit/44.1 kHz | ~900 kbps".to_string());
        let mut fast = station("Fast");
        fast.description = Some("24-bit/192 kHz | ~5580 kbps".to_string());
        let (_, stations) = watch::channel(vec![station("None"), slow, fast]);
        let app = router(Shared {
            requests,
            view,
            stations,
            logos: PathBuf::new(),
        });
        let names = |uri: &'static str| {
            let app = app.clone();
            async move {
                let response = app
                    .oneshot(HttpRequest::get(uri).body(Body::empty()).unwrap())
                    .await
                    .unwrap();
                let rows = serde_json::from_str::<serde_json::Value>(&body(response).await)
                    .unwrap()["stations"]
                    .clone();
                rows.as_array()
                    .unwrap()
                    .iter()
                    .map(|r| r["name"].as_str().unwrap().to_string())
                    .collect::<Vec<_>>()
            }
        };
        assert_eq!(
            names("/api/stations?sort=bitrate&dir=desc").await,
            ["Fast", "Slow", "None"]
        );
        assert_eq!(
            names("/api/stations?sort=bitrate").await,
            ["Slow", "Fast", "None"]
        );
        // no column: the order of the playlist
        assert_eq!(names("/api/stations").await, ["None", "Slow", "Fast"]);
    }

    #[tokio::test]
    async fn a_button_becomes_a_request_for_the_player() {
        let (app, mut received) = app();
        let response = app
            .oneshot(
                HttpRequest::post("/api/play/1")
                    .header(REQUEST_HEADER, "1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        assert_eq!(received.recv().await, Some(Request::Play(1)));
    }

    #[tokio::test]
    async fn a_request_without_the_header_of_the_page_is_refused() {
        let (app, mut received) = app();
        let response = app
            .oneshot(HttpRequest::post("/api/stop").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert!(received.try_recv().is_err());
    }

    #[tokio::test]
    async fn the_settings_of_a_speaker_are_a_mode_a_step_or_auto() {
        let (app, mut received) = app();
        let post = |path: &'static str| {
            HttpRequest::post(path)
                .header(REQUEST_HEADER, "1")
                .body(Body::empty())
                .unwrap()
        };
        for (path, request) in [
            (
                "/api/renderers/2/quality/3",
                Request::SetQuality(2, Some(3)),
            ),
            (
                "/api/renderers/0/quality/auto",
                Request::SetQuality(0, None),
            ),
            (
                "/api/renderers/1/playback/direct",
                Request::SetPlayback(1, Playback::Direct),
            ),
            (
                "/api/renderers/1/playback/relay",
                Request::SetPlayback(1, Playback::Relay),
            ),
            ("/api/renderers/4/forget", Request::ForgetFormat(4)),
        ] {
            let reply = app.clone().oneshot(post(path)).await.unwrap();
            assert_eq!(reply.status(), StatusCode::ACCEPTED, "{path}");
            assert_eq!(received.recv().await, Some(request));
        }
        for path in [
            "/api/renderers/0/quality/loud",
            "/api/renderers/0/playback/fast",
        ] {
            let reply = app.clone().oneshot(post(path)).await.unwrap();
            assert_eq!(reply.status(), StatusCode::BAD_REQUEST, "{path}");
        }
        assert!(received.try_recv().is_err());
    }

    async fn get_body(app: &Router, path: &str) -> (StatusCode, String) {
        let response = app
            .clone()
            .oneshot(HttpRequest::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }

    #[tokio::test]
    async fn the_state_and_the_types_are_given_as_json() {
        let (app, _requests) = app();
        let (status, state) = get_body(&app, "/api/state").await;
        assert_eq!(status, StatusCode::OK);
        assert!(state.contains("\"search\""), "{state}");
        let (status, types) = get_body(&app, "/api/types").await;
        assert_eq!(status, StatusCode::OK);
        assert!(types.starts_with('['), "{types}");
    }

    #[tokio::test]
    async fn a_check_and_a_choice_with_a_number_are_handed_to_the_player() {
        let (app, mut requests) = app();
        for (path, expected) in [
            ("/api/check/2", Request::Check(2)),
            ("/api/renderers/1", Request::ChooseRenderer(1)),
        ] {
            let response = app
                .clone()
                .oneshot(
                    HttpRequest::post(path)
                        .header(REQUEST_HEADER, "1")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert!(
                response.status().is_success(),
                "{path}: {}",
                response.status()
            );
            assert_eq!(requests.recv().await, Some(expected));
        }
    }

    #[tokio::test]
    async fn the_events_are_a_stream_that_begins_with_what_the_page_shows() {
        let (app, _requests) = app();
        let response = app
            .oneshot(HttpRequest::get("/api/events").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/event-stream"
        );
        let mut body = response.into_body();
        let first = tokio::time::timeout(std::time::Duration::from_secs(3), body.frame())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(String::from_utf8_lossy(first.data_ref().unwrap()).starts_with("data: "));
    }

    #[tokio::test]
    async fn a_logo_is_served_from_the_small_folder_first_and_a_missing_one_is_not_found() {
        let dir = std::env::temp_dir().join(format!("web-logos-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("small")).unwrap();
        let name = "0123456789abcdef.jpg";
        std::fs::write(dir.join("small").join(name), b"small").unwrap();
        let (view_tx, view) = watch::channel(View::default());
        let (stations_tx, stations) = watch::channel(Vec::new());
        let (requests, _kept) = mpsc::channel(4);
        let app = router(Shared {
            requests,
            view,
            stations,
            logos: dir.clone(),
        });
        let (status, body) = get_body(&app, &format!("/logos/{name}")).await;
        assert_eq!((status, body.as_str()), (StatusCode::OK, "small"));
        let (status, _) = get_body(&app, "/logos/fedcba9876543210.jpg").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _) = get_body(&app, "/logos/not-a-hash.jpg").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        drop((view_tx, stations_tx));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
