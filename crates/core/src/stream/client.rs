//! Fetching a stream over `http` or `https`.
//!
//! Unlike [`crate::upnp::http`], which only talks to devices on the local network, this client
//! connects to servers on the internet, with TLS, and follows a few redirects (radio station
//! URLs very often redirect). The caller reads the body piece by piece, because a radio stream
//! never ends.

use std::time::Duration;

use http_body_util::{BodyExt, Empty};
use hyper::body::{Bytes, Incoming};
use hyper::{Request, header};
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use url::Url;

use super::StreamError;

const MAX_REDIRECTS: usize = 5;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const HEADER_TIMEOUT: Duration = Duration::from_secs(10);

/// The answer to a request: the headers, and the body still to be read.
#[derive(Debug)]
pub struct StreamResponse {
    /// The URL that finally answered, after redirects.
    pub url: Url,
    /// The `Content-Type`, if sent.
    pub content_type: Option<String>,
    body: Incoming,
}

impl StreamResponse {
    /// The next piece of the body; `None` when the server has ended the stream.
    pub async fn chunk(&mut self) -> Result<Option<Bytes>, StreamError> {
        loop {
            match self.body.frame().await {
                None => return Ok(None),
                Some(Err(error)) => return Err(StreamError::Protocol(short(&error))),
                Some(Ok(frame)) => {
                    if let Ok(data) = frame.into_data()
                        && !data.is_empty()
                    {
                        return Ok(Some(data));
                    }
                }
            }
        }
    }
}

/// A client for internet streams. Cheap to clone.
#[derive(Debug, Clone)]
pub struct StreamClient {
    client: Client<HttpsConnector<HttpConnector>, Empty<Bytes>>,
    user_agent: String,
}

impl StreamClient {
    /// Creates a client that trusts the certificates of the operating system.
    pub fn new() -> Result<StreamClient, StreamError> {
        let mut http = HttpConnector::new();
        http.enforce_http(false);
        http.set_connect_timeout(Some(CONNECT_TIMEOUT));
        http.set_nodelay(true);
        let https = HttpsConnectorBuilder::new()
            .with_native_roots()
            .map_err(|e| StreamError::Tls(e.to_string()))?
            .https_or_http()
            .enable_http1()
            .wrap_connector(http);
        let client = Client::builder(TokioExecutor::new())
            .pool_max_idle_per_host(0)
            .build(https);
        Ok(StreamClient {
            client,
            user_agent: format!(
                "cacofone-streamer/{} (+https://cacofone.com/streamer/)",
                env!("CARGO_PKG_VERSION")
            ),
        })
    }

    /// Requests `url`, following up to five redirects. Only a success status is an answer.
    pub async fn get(&self, url: &str) -> Result<StreamResponse, StreamError> {
        let mut current = Url::parse(url).map_err(|_| StreamError::InvalidUrl)?;
        for _ in 0..=MAX_REDIRECTS {
            if !matches!(current.scheme(), "http" | "https") {
                return Err(StreamError::UnsupportedScheme);
            }
            let request = Request::builder()
                .method("GET")
                .uri(current.as_str())
                .header(header::USER_AGENT, &self.user_agent)
                .header(header::ACCEPT, "*/*")
                .header(header::CONNECTION, "close")
                .body(Empty::<Bytes>::new())
                .map_err(|_| StreamError::InvalidUrl)?;
            let response = tokio::time::timeout(HEADER_TIMEOUT, self.client.request(request))
                .await
                .map_err(|_| StreamError::Timeout)?
                .map_err(map_error)?;
            let status = response.status();
            if status.is_redirection() {
                let location = response
                    .headers()
                    .get(header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| StreamError::Protocol("redirect without a location".into()))?;
                current = current
                    .join(location)
                    .map_err(|_| StreamError::Protocol("invalid redirect".into()))?;
                continue;
            }
            if !status.is_success() {
                return Err(StreamError::Status(status.as_u16()));
            }
            let content_type = response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(|v| v.trim().to_string());
            return Ok(StreamResponse {
                url: current,
                content_type,
                body: response.into_body(),
            });
        }
        Err(StreamError::Redirects)
    }
}

fn short(error: &(dyn std::error::Error + 'static)) -> String {
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(current) = source {
        if let Some(io_error) = current.downcast_ref::<std::io::Error>() {
            return io_error.kind().to_string();
        }
        source = current.source();
    }
    "protocol error".to_string()
}

fn map_error(error: hyper_util::client::legacy::Error) -> StreamError {
    let text = short(&error);
    if error.is_connect() {
        StreamError::Connect(text)
    } else {
        StreamError::Protocol(text)
    }
}
