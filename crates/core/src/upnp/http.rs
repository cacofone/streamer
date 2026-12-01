//! A small HTTP/1 client for talking to devices on the local network.
//!
//! It wraps `hyper` so that the rest of the code does not depend on its types, and it applies
//! the rules that make sense for LAN devices: no redirects, no proxies (none is configured and
//! the environment is never read), no TLS, no cookies, one connection per request
//! (`Connection: close`), a streaming limit on the size of the answer and one deadline for the
//! whole exchange. Any method can be used, including `SUBSCRIBE` and `UNSUBSCRIBE`.
//!
//! The caller is responsible for checking that the URL may be contacted at all (see
//! [`super::url::check_location`]); this module connects to whatever it is given.

use std::error::Error as _;
use std::io;
use std::time::Duration;

use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::{Method, Request};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use url::Url;

use super::error::DescriptionError;

/// Largest header block accepted from a device.
const MAX_HEADER_BYTES: usize = 64 * 1024;

/// Limits for one request.
#[derive(Debug, Clone)]
pub struct RequestOptions {
    /// Deadline for the whole exchange: connect, headers and body.
    pub total_timeout: Duration,
    /// The most body bytes read; more is [`DescriptionError::TooLarge`].
    pub max_body_bytes: usize,
    /// Whether to read the body of answers whose status is not 2xx. Off, they come back with an
    /// empty body, which saves time on error pages. SOAP faults (later) need it on.
    pub read_error_bodies: bool,
}

/// An answer from a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    /// The status code.
    pub status: u16,
    /// Header names (lowercase) and values (non-text values are skipped).
    pub headers: Vec<(String, String)>,
    /// The body, at most [`RequestOptions::max_body_bytes`] bytes.
    pub body: Vec<u8>,
}

impl HttpResponse {
    /// The value of a header (name in any case).
    pub fn header(&self, name: &str) -> Option<&str> {
        let wanted = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(n, _)| *n == wanted)
            .map(|(_, v)| v.as_str())
    }
}

/// The client. Cheap to clone.
#[derive(Debug, Clone)]
pub struct HttpClient {
    client: Client<HttpConnector, Full<Bytes>>,
}

impl HttpClient {
    /// Creates a client whose connections time out after `connect_timeout`.
    pub fn new(connect_timeout: Duration) -> HttpClient {
        let mut connector = HttpConnector::new();
        connector.set_connect_timeout(Some(connect_timeout));
        connector.set_nodelay(true);
        let client = Client::builder(TokioExecutor::new())
            .pool_max_idle_per_host(0)
            .http1_max_buf_size(MAX_HEADER_BYTES)
            .build(connector);
        HttpClient { client }
    }

    /// Sends a request and reads the answer within the limits of `options`.
    ///
    /// `method` is any HTTP token (`GET`, `POST`, `SUBSCRIBE`, ...). `headers` are added to the
    /// request next to `Connection: close`, which is always sent. Redirects are not followed:
    /// a `3xx` answer is returned as it is.
    pub async fn request(
        &self,
        method: &str,
        url: &Url,
        headers: &[(&str, &str)],
        body: Vec<u8>,
        options: &RequestOptions,
    ) -> Result<HttpResponse, DescriptionError> {
        let method = Method::from_bytes(method.as_bytes())
            .map_err(|_| DescriptionError::Http("invalid method".to_string()))?;
        let mut builder = Request::builder()
            .method(method)
            .uri(url.as_str())
            .header("connection", "close");
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        let request = builder
            .body(Full::new(Bytes::from(body)))
            .map_err(|_| DescriptionError::Http("invalid request".to_string()))?;

        let exchange = async {
            let response = self
                .client
                .request(request)
                .await
                .map_err(map_client_error)?;
            let (parts, mut incoming) = response.into_parts();
            let status = parts.status.as_u16();
            let headers = parts
                .headers
                .iter()
                .filter_map(|(name, value)| {
                    Some((name.as_str().to_string(), value.to_str().ok()?.to_string()))
                })
                .collect();
            let mut body = Vec::new();
            if parts.status.is_success() || options.read_error_bodies {
                while let Some(frame) = incoming.frame().await {
                    let frame = frame.map_err(|e| DescriptionError::Http(short(&e)))?;
                    if let Some(data) = frame.data_ref() {
                        if body.len() + data.len() > options.max_body_bytes {
                            return Err(DescriptionError::TooLarge);
                        }
                        body.extend_from_slice(data);
                    }
                }
            }
            Ok(HttpResponse {
                status,
                headers,
                body,
            })
        };
        tokio::time::timeout(options.total_timeout, exchange)
            .await
            .map_err(|_| DescriptionError::Timeout)?
    }
}

/// A short description of a transport error: the I/O error underneath if there is one.
fn short(error: &(dyn std::error::Error + 'static)) -> String {
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(current) = source {
        if let Some(io_error) = current.downcast_ref::<io::Error>() {
            return io_error.kind().to_string();
        }
        source = current.source();
    }
    "protocol error".to_string()
}

fn map_client_error(error: hyper_util::client::legacy::Error) -> DescriptionError {
    let timed_out = {
        let mut source: Option<&(dyn std::error::Error + 'static)> = error.source();
        let mut found = false;
        while let Some(current) = source {
            if current
                .downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::TimedOut)
            {
                found = true;
                break;
            }
            source = current.source();
        }
        found
    };
    if timed_out {
        DescriptionError::Timeout
    } else if error.is_connect() {
        DescriptionError::Connect(short(&error))
    } else {
        DescriptionError::Http(short(&error))
    }
}
