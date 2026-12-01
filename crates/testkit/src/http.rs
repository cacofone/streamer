//! A small hand-written HTTP/1.1 server for fake devices.
//!
//! It serves the description document, icons and placeholder SCPD documents, records every
//! request, counts simultaneous connections, and can misbehave in the ways real devices do
//! (see [`HttpBehavior`]). Routing is by method and path through a table, so that SOAP
//! control and event subscriptions can be added later without rewriting the server.

use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::xml::DeviceSpec;

/// Largest request head accepted.
const MAX_HEAD: usize = 16 * 1024;
/// Largest request body accepted.
const MAX_BODY: usize = 1024 * 1024;
/// How much of a request body is recorded.
const RECORDED_BODY: usize = 64 * 1024;
/// How long an idle keep-alive connection is kept.
const IDLE: Duration = Duration::from_secs(10);

/// A tiny valid PNG, served for every icon.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xfc, 0xff, 0xff, 0x3f,
    0x00, 0x05, 0xfe, 0x02, 0xfe, 0xa7, 0x35, 0x81, 0x84, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e,
    0x44, 0xae, 0x42, 0x60, 0x82,
];

/// A placeholder service description (SCPD) without actions.
const SCPD: &str = "<?xml version=\"1.0\"?>\n<scpd xmlns=\"urn:schemas-upnp-org:service-1-0\">\n  \
    <specVersion><major>1</major><minor>0</minor></specVersion>\n  <actionList/>\n  \
    <serviceStateTable/>\n</scpd>\n";

/// How the server answers a request for the description document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpBehavior {
    /// `200` with the document.
    Normal,
    /// This status code with a short text body.
    Status(u16),
    /// `302` to this location.
    Redirect(String),
    /// Wait this long, then answer normally.
    Delay(Duration),
    /// Send the body in small pieces with pauses in between.
    Trickle {
        /// Size of each piece.
        bytes_per_chunk: usize,
        /// Pause between pieces.
        interval: Duration,
    },
    /// Read the request and never answer.
    Hang,
    /// Announce the full length, send half of the body and close the connection.
    CloseEarly,
    /// Send the document with chunked transfer encoding.
    Chunked,
    /// Answer normally, but with `Content-Type: text/plain`.
    WrongContentType,
    /// Send a body of this many bytes (the document padded with filler), generated on the fly.
    Huge {
        /// Total body size.
        bytes: usize,
        /// Whether `Content-Length` is sent (otherwise chunked encoding is used).
        content_length: bool,
    },
}

/// A request the server received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedRequest {
    /// The method, for example `GET` or `SUBSCRIBE`.
    pub method: String,
    /// The path without the query.
    pub path: String,
    /// The query string, if any.
    pub query: Option<String>,
    /// Request headers, with lowercased names.
    pub headers: Vec<(String, String)>,
    /// The client's address.
    pub peer: SocketAddr,
    /// The first 64 KiB of the body.
    pub body: Vec<u8>,
}

impl RecordedRequest {
    /// The value of a header (name in any case).
    pub fn header(&self, name: &str) -> Option<&str> {
        let wanted = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(n, _)| *n == wanted)
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Debug, Clone)]
enum RouteBody {
    Description,
    Static {
        content_type: &'static str,
        body: Vec<u8>,
        status: u16,
    },
    Echo,
}

#[derive(Debug, Clone)]
struct Route {
    /// `None` accepts any method.
    method: Option<&'static str>,
    path: String,
    body: RouteBody,
}

struct State {
    routes: Mutex<Vec<Route>>,
    description: Mutex<Vec<u8>>,
    description_path: Mutex<String>,
    behavior: Mutex<HttpBehavior>,
    requests: Mutex<Vec<RecordedRequest>>,
    keep_alive: AtomicBool,
    server_header: String,
    last_modified: Option<String>,
    active: AtomicUsize,
    max_active: AtomicUsize,
    bytes_sent: AtomicU64,
    shutdown: watch::Sender<bool>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The HTTP server of a fake device.
pub struct HttpServer {
    addr: SocketAddr,
    state: Arc<State>,
    accept: Option<JoinHandle<()>>,
}

impl HttpServer {
    /// Starts a server for `spec` on a random loopback port.
    pub async fn start(spec: &DeviceSpec) -> io::Result<HttpServer> {
        HttpServer::start_on(spec, SocketAddr::from(([127, 0, 0, 1], 0))).await
    }

    /// Starts a server for `spec` listening on `bind` (port 0 picks a free port).
    pub async fn start_on(spec: &DeviceSpec, bind: SocketAddr) -> io::Result<HttpServer> {
        let listener = TcpListener::bind(bind).await?;
        let addr = listener.local_addr()?;
        let (shutdown, _) = watch::channel(false);

        let mut routes = vec![Route {
            method: Some("GET"),
            path: spec.description_path.clone(),
            body: RouteBody::Description,
        }];
        for node in spec.nodes() {
            for (_, path) in &node.icons {
                routes.push(Route {
                    method: Some("GET"),
                    path: path.clone(),
                    body: RouteBody::Static {
                        content_type: "image/png",
                        body: PNG.to_vec(),
                        status: 200,
                    },
                });
            }
            for service in &node.services {
                routes.push(Route {
                    method: Some("GET"),
                    path: service.scpd_path.clone(),
                    body: RouteBody::Static {
                        content_type: "text/xml; charset=\"utf-8\"",
                        body: SCPD.as_bytes().to_vec(),
                        status: 200,
                    },
                });
                // Control and events are not implemented yet; answer clearly instead of 404.
                routes.push(Route {
                    method: Some("POST"),
                    path: service.control_path.clone(),
                    body: RouteBody::Static {
                        content_type: "text/plain",
                        body: b"not implemented".to_vec(),
                        status: 501,
                    },
                });
                for method in ["SUBSCRIBE", "UNSUBSCRIBE"] {
                    routes.push(Route {
                        method: Some(method),
                        path: service.event_path.clone(),
                        body: RouteBody::Static {
                            content_type: "text/plain",
                            body: b"not implemented".to_vec(),
                            status: 501,
                        },
                    });
                }
            }
        }
        // A helper for client tests: accepts every method and records it.
        routes.push(Route {
            method: None,
            path: "/echo".to_string(),
            body: RouteBody::Echo,
        });

        let state = Arc::new(State {
            routes: Mutex::new(routes),
            description: Mutex::new(spec.xml(&addr.to_string()).into_bytes()),
            description_path: Mutex::new(spec.description_path.clone()),
            behavior: Mutex::new(HttpBehavior::Normal),
            requests: Mutex::new(Vec::new()),
            keep_alive: AtomicBool::new(spec.keep_alive),
            server_header: spec.server_header.clone(),
            last_modified: spec.last_modified.clone(),
            active: AtomicUsize::new(0),
            max_active: AtomicUsize::new(0),
            bytes_sent: AtomicU64::new(0),
            shutdown,
        });

        let accept_state = state.clone();
        let accept = tokio::spawn(async move {
            let mut stop = accept_state.shutdown.subscribe();
            loop {
                tokio::select! {
                    _ = stop.wait_for(|stopped| *stopped) => break,
                    accepted = listener.accept() => {
                        let Ok((stream, peer)) = accepted else { continue };
                        tokio::spawn(connection(stream, peer, accept_state.clone()));
                    }
                }
            }
        });
        Ok(HttpServer {
            addr,
            state,
            accept: Some(accept),
        })
    }

    /// The address the server listens on.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Sets how the description document is answered.
    pub fn set_behavior(&self, behavior: HttpBehavior) {
        *lock(&self.state.behavior) = behavior;
    }

    /// Replaces the description document.
    pub fn set_description(&self, xml: String) {
        *lock(&self.state.description) = xml.into_bytes();
    }

    /// Moves the description document to another path (the old path then answers `404`).
    pub fn set_description_path(&self, path: &str) {
        let mut current = lock(&self.state.description_path);
        let mut routes = lock(&self.state.routes);
        for route in routes.iter_mut() {
            if matches!(route.body, RouteBody::Description) && route.path == *current {
                route.path = path.to_string();
            }
        }
        *current = path.to_string();
    }

    /// Whether connections are kept open after a response.
    pub fn set_keep_alive(&self, on: bool) {
        self.state.keep_alive.store(on, Ordering::Relaxed);
    }

    /// Everything received so far, in order.
    pub fn requests(&self) -> Vec<RecordedRequest> {
        lock(&self.state.requests).clone()
    }

    /// Forgets the recorded requests.
    pub fn clear_requests(&self) {
        lock(&self.state.requests).clear();
    }

    /// The highest number of simultaneously open connections seen.
    pub fn max_concurrent(&self) -> usize {
        self.state.max_active.load(Ordering::Relaxed)
    }

    /// The number of connections open right now.
    pub fn active(&self) -> usize {
        self.state.active.load(Ordering::Relaxed)
    }

    /// Body bytes written so far (to see whether a client stopped reading early).
    pub fn bytes_sent(&self) -> u64 {
        self.state.bytes_sent.load(Ordering::Relaxed)
    }

    /// Stops the server: the listener and all connections are closed.
    pub async fn stop(mut self) {
        self.state.shutdown.send_replace(true);
        if let Some(accept) = self.accept.take() {
            let _ = accept.await;
        }
    }
}

impl Drop for HttpServer {
    fn drop(&mut self) {
        self.state.shutdown.send_replace(true);
    }
}

async fn connection(stream: TcpStream, peer: SocketAddr, state: Arc<State>) {
    let now = state.active.fetch_add(1, Ordering::SeqCst) + 1;
    state.max_active.fetch_max(now, Ordering::SeqCst);
    let mut stop = state.shutdown.subscribe();
    tokio::select! {
        () = serve(stream, peer, &state) => {}
        _ = stop.wait_for(|stopped| *stopped) => {}
    }
    state.active.fetch_sub(1, Ordering::SeqCst);
}

struct Request {
    method: String,
    path: String,
    query: Option<String>,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

enum Read {
    Request(Request),
    Closed,
    TooBig,
}

async fn serve(mut stream: TcpStream, peer: SocketAddr, state: &State) {
    loop {
        let request = match tokio::time::timeout(IDLE, read_request(&mut stream)).await {
            Ok(Ok(Read::Request(request))) => request,
            Ok(Ok(Read::TooBig)) => {
                let _ = respond(&mut stream, state, 413, "text/plain", b"too large", false).await;
                return;
            }
            _ => return,
        };
        lock(&state.requests).push(RecordedRequest {
            method: request.method.clone(),
            path: request.path.clone(),
            query: request.query.clone(),
            headers: request.headers.clone(),
            peer,
            body: request.body.iter().take(RECORDED_BODY).copied().collect(),
        });

        let keep_alive = state.keep_alive.load(Ordering::Relaxed)
            && request
                .headers
                .iter()
                .all(|(n, v)| !(n == "connection" && v.eq_ignore_ascii_case("close")));
        let keep = match route(state, &request) {
            Routed::Description => serve_description(&mut stream, state, keep_alive).await,
            Routed::Static {
                status,
                content_type,
                body,
            } => respond(&mut stream, state, status, content_type, &body, keep_alive).await,
            Routed::Echo => respond(&mut stream, state, 200, "text/plain", b"OK", keep_alive).await,
            Routed::NotFound => {
                respond(
                    &mut stream,
                    state,
                    404,
                    "text/plain",
                    b"not found",
                    keep_alive,
                )
                .await
            }
            Routed::MethodNotAllowed => {
                respond(
                    &mut stream,
                    state,
                    405,
                    "text/plain",
                    b"method not allowed",
                    keep_alive,
                )
                .await
            }
        };
        if !keep.unwrap_or(false) {
            return;
        }
    }
}

enum Routed {
    Description,
    Static {
        status: u16,
        content_type: &'static str,
        body: Vec<u8>,
    },
    Echo,
    NotFound,
    MethodNotAllowed,
}

fn route(state: &State, request: &Request) -> Routed {
    let routes = lock(&state.routes);
    let mut path_known = false;
    for route in routes.iter().filter(|r| r.path == request.path) {
        path_known = true;
        if route.method.is_none_or(|m| m == request.method) {
            return match &route.body {
                RouteBody::Description => Routed::Description,
                RouteBody::Echo => Routed::Echo,
                RouteBody::Static {
                    content_type,
                    body,
                    status,
                } => Routed::Static {
                    status: *status,
                    content_type,
                    body: body.clone(),
                },
            };
        }
    }
    if path_known {
        Routed::MethodNotAllowed
    } else {
        Routed::NotFound
    }
}

async fn read_request(stream: &mut TcpStream) -> io::Result<Read> {
    let mut data = Vec::new();
    let mut buffer = [0u8; 4096];
    let head_end = loop {
        if let Some(position) = find(&data, b"\r\n\r\n") {
            break position;
        }
        if data.len() > MAX_HEAD {
            return Ok(Read::TooBig);
        }
        let n = stream.read(&mut buffer).await?;
        if n == 0 {
            return Ok(Read::Closed);
        }
        data.extend_from_slice(&buffer[..n]);
    };
    let head = String::from_utf8_lossy(&data[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let target = parts.next().unwrap_or("/");
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path.to_string(), Some(query.to_string())),
        None => (target.to_string(), None),
    };
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(n, v)| (n.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    let length: usize = headers
        .iter()
        .find(|(n, _)| n == "content-length")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    if length > MAX_BODY {
        return Ok(Read::TooBig);
    }
    let mut body = data[head_end + 4..].to_vec();
    while body.len() < length {
        let n = stream.read(&mut buffer).await?;
        if n == 0 {
            return Ok(Read::Closed);
        }
        body.extend_from_slice(&buffer[..n]);
    }
    body.truncate(length);
    Ok(Read::Request(Request {
        method,
        path,
        query,
        headers,
        body,
    }))
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        302 => "Found",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

fn head(
    state: &State,
    status: u16,
    content_type: &str,
    keep_alive: bool,
    extra: &[String],
) -> String {
    let mut head = format!(
        "HTTP/1.1 {status} {}\r\nCONTENT-TYPE: {content_type}\r\nSERVER: {}\r\nCONNECTION: {}\r\n",
        reason(status),
        state.server_header,
        if keep_alive { "keep-alive" } else { "close" },
    );
    if let Some(last_modified) = &state.last_modified {
        head.push_str(&format!("LAST-MODIFIED: {last_modified}\r\n"));
    }
    for line in extra {
        head.push_str(line);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    head
}

/// Sends a complete response. Returns whether the connection stays open.
async fn respond(
    stream: &mut TcpStream,
    state: &State,
    status: u16,
    content_type: &str,
    body: &[u8],
    keep_alive: bool,
) -> io::Result<bool> {
    let length = format!("CONTENT-LENGTH: {}", body.len());
    let head = head(state, status, content_type, keep_alive, &[length]);
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body).await?;
    state
        .bytes_sent
        .fetch_add(body.len() as u64, Ordering::Relaxed);
    Ok(keep_alive)
}

async fn write_chunk(stream: &mut TcpStream, state: &State, data: &[u8]) -> io::Result<()> {
    stream
        .write_all(format!("{:x}\r\n", data.len()).as_bytes())
        .await?;
    stream.write_all(data).await?;
    stream.write_all(b"\r\n").await?;
    state
        .bytes_sent
        .fetch_add(data.len() as u64, Ordering::Relaxed);
    Ok(())
}

async fn serve_description(
    stream: &mut TcpStream,
    state: &State,
    keep_alive: bool,
) -> io::Result<bool> {
    let body = lock(&state.description).clone();
    let behavior = lock(&state.behavior).clone();
    let xml = "text/xml; charset=\"utf-8\"";
    match behavior {
        HttpBehavior::Normal => respond(stream, state, 200, xml, &body, keep_alive).await,
        HttpBehavior::WrongContentType => {
            respond(stream, state, 200, "text/plain", &body, keep_alive).await
        }
        HttpBehavior::Status(code) => {
            respond(stream, state, code, "text/plain", b"status", keep_alive).await
        }
        HttpBehavior::Redirect(location) => {
            let extra = [
                format!("LOCATION: {location}"),
                "CONTENT-LENGTH: 0".to_string(),
            ];
            let head = head(state, 302, "text/plain", keep_alive, &extra);
            stream.write_all(head.as_bytes()).await?;
            Ok(keep_alive)
        }
        HttpBehavior::Delay(delay) => {
            tokio::time::sleep(delay).await;
            respond(stream, state, 200, xml, &body, keep_alive).await
        }
        HttpBehavior::Trickle {
            bytes_per_chunk,
            interval,
        } => {
            let length = format!("CONTENT-LENGTH: {}", body.len());
            let head = head(state, 200, xml, false, &[length]);
            stream.write_all(head.as_bytes()).await?;
            for piece in body.chunks(bytes_per_chunk.max(1)) {
                stream.write_all(piece).await?;
                stream.flush().await?;
                state
                    .bytes_sent
                    .fetch_add(piece.len() as u64, Ordering::Relaxed);
                tokio::time::sleep(interval).await;
            }
            Ok(false)
        }
        HttpBehavior::Hang => {
            std::future::pending::<()>().await;
            Ok(false)
        }
        HttpBehavior::CloseEarly => {
            let length = format!("CONTENT-LENGTH: {}", body.len());
            let head = head(state, 200, xml, false, &[length]);
            stream.write_all(head.as_bytes()).await?;
            let half = &body[..body.len() / 2];
            stream.write_all(half).await?;
            state
                .bytes_sent
                .fetch_add(half.len() as u64, Ordering::Relaxed);
            Ok(false)
        }
        HttpBehavior::Chunked => {
            let head = head(
                state,
                200,
                xml,
                keep_alive,
                &["TRANSFER-ENCODING: chunked".to_string()],
            );
            stream.write_all(head.as_bytes()).await?;
            let third = body.len().div_ceil(3).max(1);
            for piece in body.chunks(third) {
                write_chunk(stream, state, piece).await?;
            }
            stream.write_all(b"0\r\n\r\n").await?;
            Ok(keep_alive)
        }
        HttpBehavior::Huge {
            bytes,
            content_length,
        } => {
            let total = bytes.max(body.len());
            let extra = if content_length {
                format!("CONTENT-LENGTH: {total}")
            } else {
                "TRANSFER-ENCODING: chunked".to_string()
            };
            let head = head(state, 200, xml, false, &[extra]);
            stream.write_all(head.as_bytes()).await?;
            let filler = [b' '; 8192];
            let mut remaining = total;
            let mut first = true;
            while remaining > 0 {
                let piece: &[u8] = if first {
                    first = false;
                    &body
                } else {
                    &filler[..remaining.min(filler.len())]
                };
                let result = if content_length {
                    stream.write_all(piece).await.map(|()| {
                        state
                            .bytes_sent
                            .fetch_add(piece.len() as u64, Ordering::Relaxed);
                    })
                } else {
                    write_chunk(stream, state, piece).await
                };
                if result.is_err() {
                    return Ok(false);
                }
                remaining = remaining.saturating_sub(piece.len());
            }
            if !content_length {
                let _ = stream.write_all(b"0\r\n\r\n").await;
            }
            Ok(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::Preset;

    /// What a plain TCP client gets back.
    struct Reply {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    impl Reply {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        }
    }

    /// Sends one request and reads until the server closes the connection.
    async fn request(addr: SocketAddr, method: &str, path: &str, body: &str) -> Reply {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        let text = format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(text.as_bytes()).await.unwrap();
        let mut raw = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut raw)).await;
        parse_reply(&raw)
    }

    fn parse_reply(raw: &[u8]) -> Reply {
        let end = find(raw, b"\r\n\r\n").expect("a complete head");
        let head = String::from_utf8_lossy(&raw[..end]).into_owned();
        let mut lines = head.split("\r\n");
        let status = lines
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        let headers = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(n, v)| (n.trim().to_string(), v.trim().to_string()))
            .collect();
        Reply {
            status,
            headers,
            body: raw[end + 4..].to_vec(),
        }
    }

    fn decode_chunked(mut data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let line_end = find(data, b"\r\n").expect("chunk size line");
            let size =
                usize::from_str_radix(std::str::from_utf8(&data[..line_end]).unwrap(), 16).unwrap();
            data = &data[line_end + 2..];
            if size == 0 {
                return out;
            }
            out.extend_from_slice(&data[..size]);
            data = &data[size + 2..];
        }
    }

    async fn server(preset: Preset) -> (HttpServer, DeviceSpec) {
        let spec = preset.build("Test Room");
        let server = HttpServer::start(&spec).await.unwrap();
        (server, spec)
    }

    #[tokio::test]
    async fn serves_the_description() {
        let (server, spec) = server(Preset::RendererFlat).await;
        let reply = request(server.addr(), "GET", &spec.description_path, "").await;
        assert_eq!(reply.status, 200);
        assert_eq!(
            reply.header("content-type"),
            Some("text/xml; charset=\"utf-8\"")
        );
        assert_eq!(
            reply
                .header("content-length")
                .unwrap()
                .parse::<usize>()
                .unwrap(),
            reply.body.len()
        );
        assert_eq!(
            String::from_utf8(reply.body.clone()).unwrap(),
            spec.xml(&server.addr().to_string())
        );
        assert_eq!(reply.header("server"), Some("Linux"));
        assert_eq!(
            reply.header("last-modified"),
            Some("Thu, 01 Jan 1970 00:00:12 GMT")
        );
    }

    #[tokio::test]
    async fn routes_icons_scpd_and_control() {
        let (server, spec) = server(Preset::RendererFlat).await;
        let icon = &spec.root.icons[0].1;
        let reply = request(server.addr(), "GET", icon, "").await;
        assert_eq!(
            (reply.status, reply.header("content-type")),
            (200, Some("image/png"))
        );
        assert_eq!(&reply.body[1..4], b"PNG");

        let service = &spec.root.services[0];
        let scpd = request(server.addr(), "GET", &service.scpd_path, "").await;
        assert_eq!(scpd.status, 200);
        assert!(String::from_utf8_lossy(&scpd.body).contains("<scpd"));

        // control and events exist but are not implemented yet
        assert_eq!(
            request(server.addr(), "POST", &service.control_path, "x")
                .await
                .status,
            501
        );
        assert_eq!(
            request(server.addr(), "SUBSCRIBE", &service.event_path, "")
                .await
                .status,
            501
        );
    }

    #[tokio::test]
    async fn unknown_paths_are_404_and_wrong_methods_405() {
        let (server, spec) = server(Preset::RendererFlat).await;
        assert_eq!(
            request(server.addr(), "GET", "/nothing", "").await.status,
            404
        );
        assert_eq!(
            request(server.addr(), "POST", &spec.description_path, "")
                .await
                .status,
            405
        );
        assert_eq!(
            request(server.addr(), "DELETE", &spec.description_path, "")
                .await
                .status,
            405
        );
    }

    #[tokio::test]
    async fn the_echo_route_accepts_any_method_and_records_it() {
        let (server, _) = server(Preset::RendererFlat).await;
        for method in ["GET", "POST", "SUBSCRIBE", "NOTIFY", "M-POST"] {
            let reply = request(server.addr(), method, "/echo?a=1", "payload").await;
            assert_eq!(reply.status, 200, "{method}");
        }
        let recorded = server.requests();
        let methods: Vec<&str> = recorded.iter().map(|r| r.method.as_str()).collect();
        assert_eq!(methods, ["GET", "POST", "SUBSCRIBE", "NOTIFY", "M-POST"]);
        assert!(
            recorded
                .iter()
                .all(|r| r.path == "/echo" && r.query.as_deref() == Some("a=1"))
        );
        assert!(recorded.iter().all(|r| r.body == b"payload"));
        assert_eq!(
            recorded[0].header("HOST"),
            Some(server.addr().to_string().as_str())
        );
        server.clear_requests();
        assert!(server.requests().is_empty());
    }

    #[tokio::test]
    async fn status_redirect_and_content_type_behaviors() {
        let (server, spec) = server(Preset::RendererFlat).await;
        let path = spec.description_path.clone();

        server.set_behavior(HttpBehavior::Status(503));
        assert_eq!(request(server.addr(), "GET", &path, "").await.status, 503);

        server.set_behavior(HttpBehavior::Redirect("http://127.0.0.1:1/x".into()));
        let reply = request(server.addr(), "GET", &path, "").await;
        assert_eq!(reply.status, 302);
        assert_eq!(reply.header("location"), Some("http://127.0.0.1:1/x"));

        server.set_behavior(HttpBehavior::WrongContentType);
        let reply = request(server.addr(), "GET", &path, "").await;
        assert_eq!(reply.header("content-type"), Some("text/plain"));
        assert!(String::from_utf8_lossy(&reply.body).contains("<root"));
    }

    #[tokio::test]
    async fn the_delay_behavior_waits() {
        let (server, spec) = server(Preset::RendererFlat).await;
        server.set_behavior(HttpBehavior::Delay(Duration::from_millis(250)));
        let started = std::time::Instant::now();
        let reply = request(server.addr(), "GET", &spec.description_path, "").await;
        assert_eq!(reply.status, 200);
        assert!(started.elapsed() >= Duration::from_millis(250));
    }

    #[tokio::test]
    async fn the_chunked_behavior_sends_chunks_that_decode_to_the_document() {
        let (server, spec) = server(Preset::RendererFlat).await;
        server.set_behavior(HttpBehavior::Chunked);
        let reply = request(server.addr(), "GET", &spec.description_path, "").await;
        assert_eq!(reply.header("transfer-encoding"), Some("chunked"));
        assert!(reply.header("content-length").is_none());
        assert_eq!(
            String::from_utf8(decode_chunked(&reply.body)).unwrap(),
            spec.xml(&server.addr().to_string())
        );
    }

    #[tokio::test]
    async fn the_trickle_behavior_is_slow_but_complete() {
        let (server, spec) = server(Preset::RendererFlat).await;
        let xml = spec.xml(&server.addr().to_string());
        server.set_behavior(HttpBehavior::Trickle {
            bytes_per_chunk: xml.len() / 4 + 1,
            interval: Duration::from_millis(60),
        });
        let started = std::time::Instant::now();
        let reply = request(server.addr(), "GET", &spec.description_path, "").await;
        assert_eq!(reply.body, xml.as_bytes());
        assert!(started.elapsed() >= Duration::from_millis(200));
    }

    #[tokio::test]
    async fn the_close_early_behavior_truncates_the_body() {
        let (server, spec) = server(Preset::RendererFlat).await;
        server.set_behavior(HttpBehavior::CloseEarly);
        let reply = request(server.addr(), "GET", &spec.description_path, "").await;
        let announced: usize = reply.header("content-length").unwrap().parse().unwrap();
        assert!(reply.body.len() < announced);
        assert!(!reply.body.is_empty());
    }

    #[tokio::test]
    async fn the_hang_behavior_never_answers_but_records_the_request() {
        let (server, spec) = server(Preset::RendererFlat).await;
        server.set_behavior(HttpBehavior::Hang);
        let mut stream = TcpStream::connect(server.addr()).await.unwrap();
        stream
            .write_all(
                format!("GET {} HTTP/1.1\r\nHost: x\r\n\r\n", spec.description_path).as_bytes(),
            )
            .await
            .unwrap();
        let mut buffer = [0u8; 64];
        let result =
            tokio::time::timeout(Duration::from_millis(300), stream.read(&mut buffer)).await;
        assert!(result.is_err(), "no answer expected");
        assert_eq!(server.requests().len(), 1);
        assert_eq!(server.active(), 1);
    }

    #[tokio::test]
    async fn huge_bodies_are_generated_on_the_fly_and_stop_when_the_client_leaves() {
        let (server, spec) = server(Preset::RendererFlat).await;
        server.set_behavior(HttpBehavior::Huge {
            bytes: 200 * 1024 * 1024,
            content_length: true,
        });
        let mut stream = TcpStream::connect(server.addr()).await.unwrap();
        stream
            .write_all(
                format!("GET {} HTTP/1.1\r\nHost: x\r\n\r\n", spec.description_path).as_bytes(),
            )
            .await
            .unwrap();
        let mut buffer = vec![0u8; 64 * 1024];
        let mut read = 0usize;
        while read < 256 * 1024 {
            let n = stream.read(&mut buffer).await.unwrap();
            assert!(n > 0);
            read += n;
        }
        drop(stream);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let sent = server.bytes_sent();
        assert!(
            sent < 100 * 1024 * 1024,
            "the server must stop writing, sent {sent}"
        );
        assert_eq!(server.active(), 0, "the connection is gone");
    }

    #[tokio::test]
    async fn huge_bodies_without_content_length_use_chunked_encoding() {
        let (server, spec) = server(Preset::RendererFlat).await;
        let size = 100_000;
        server.set_behavior(HttpBehavior::Huge {
            bytes: size,
            content_length: false,
        });
        let reply = request(server.addr(), "GET", &spec.description_path, "").await;
        assert_eq!(reply.header("transfer-encoding"), Some("chunked"));
        assert_eq!(decode_chunked(&reply.body).len(), size);
    }

    #[tokio::test]
    async fn concurrent_connections_are_counted() {
        let (server, spec) = server(Preset::RendererFlat).await;
        server.set_behavior(HttpBehavior::Delay(Duration::from_millis(300)));
        let addr = server.addr();
        let path = spec.description_path.clone();
        let mut tasks = Vec::new();
        for _ in 0..5 {
            let path = path.clone();
            tasks.push(tokio::spawn(async move {
                request(addr, "GET", &path, "").await.status
            }));
        }
        for task in tasks {
            assert_eq!(task.await.unwrap(), 200);
        }
        assert_eq!(server.max_concurrent(), 5);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(server.active(), 0);
    }

    #[tokio::test]
    async fn keep_alive_follows_the_preset() {
        // renderer-flat keeps connections open: two requests on one connection
        let (server, spec) = server(Preset::RendererFlat).await;
        let mut stream = TcpStream::connect(server.addr()).await.unwrap();
        for _ in 0..2 {
            stream
                .write_all(
                    format!("GET {} HTTP/1.1\r\nHost: x\r\n\r\n", spec.description_path).as_bytes(),
                )
                .await
                .unwrap();
            let mut raw = Vec::new();
            let mut buffer = [0u8; 4096];
            let expected = spec.xml(&server.addr().to_string()).len();
            loop {
                let n = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buffer))
                    .await
                    .unwrap()
                    .unwrap();
                raw.extend_from_slice(&buffer[..n]);
                if let Some(end) = find(&raw, b"\r\n\r\n")
                    && raw.len() >= end + 4 + expected
                {
                    break;
                }
                assert!(n > 0, "the connection must stay open");
            }
            let reply = parse_reply(&raw);
            assert_eq!(reply.header("connection"), Some("keep-alive"));
        }
        assert_eq!(server.requests().len(), 2);
        assert_eq!(server.max_concurrent(), 1);

        // box-with-embedded closes after every response
        let (server, spec) = self::server(Preset::BoxWithEmbedded).await;
        let reply = request(server.addr(), "GET", &spec.description_path, "").await;
        assert_eq!(reply.header("connection"), Some("close"));
    }

    #[tokio::test]
    async fn the_description_and_its_path_can_change() {
        let (server, spec) = server(Preset::RendererFlat).await;
        server.set_description("<new/>".to_string());
        let reply = request(server.addr(), "GET", &spec.description_path, "").await;
        assert_eq!(reply.body, b"<new/>");

        server.set_description_path("/moved.xml");
        assert_eq!(
            request(server.addr(), "GET", &spec.description_path, "")
                .await
                .status,
            404
        );
        assert_eq!(
            request(server.addr(), "GET", "/moved.xml", "").await.body,
            b"<new/>"
        );
    }

    #[tokio::test]
    async fn oversized_requests_are_refused() {
        let (server, _) = server(Preset::RendererFlat).await;
        let mut stream = TcpStream::connect(server.addr()).await.unwrap();
        let head = format!(
            "POST /echo HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            MAX_BODY + 1
        );
        stream.write_all(head.as_bytes()).await.unwrap();
        let mut raw = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut raw)).await;
        assert_eq!(parse_reply(&raw).status, 413);
    }

    #[tokio::test]
    async fn stopping_frees_the_port_and_closes_connections() {
        let (server, _) = server(Preset::RendererFlat).await;
        let addr = server.addr();
        server.set_behavior(HttpBehavior::Hang);
        let mut stream = TcpStream::connect(addr).await.unwrap();
        stream
            .write_all(b"GET /description.xml HTTP/1.1\r\n\r\n")
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;

        server.stop().await;
        let mut buffer = [0u8; 16];
        let read = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buffer))
            .await
            .expect("the connection is closed")
            .unwrap_or(0);
        assert_eq!(read, 0);
        // nobody listens any more, and the port can be bound again
        assert!(TcpStream::connect(addr).await.is_err());
        assert!(TcpListener::bind(addr).await.is_ok());
    }
}
