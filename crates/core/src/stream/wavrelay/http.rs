//! The carrier of a speaker on the network: a TCP listener that answers HTTP.

use std::net::{IpAddr, SocketAddr};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::carrier::{Boxed, Carrier, Io, Link, Method, Reply, Request};
use super::{LIVE_FEATURES, MAX_REQUEST, STREAM_PATH};
use crate::stream::StreamError;

fn io_error(error: &std::io::Error) -> StreamError {
    StreamError::Io(error.kind().to_string())
}

/// Listens at an address of this computer that the speaker can reach.
pub(crate) struct HttpCarrier {
    listener: TcpListener,
    url: String,
}

impl HttpCarrier {
    /// Binds `address` at `port`, or at another port when that one is taken.
    pub(crate) async fn bind(address: IpAddr, port: u16) -> Result<HttpCarrier, StreamError> {
        let listener = match TcpListener::bind(SocketAddr::new(address, port)).await {
            Ok(listener) => listener,
            Err(error) => {
                tracing::debug!(%error, port, "relay: the port is taken, using another");
                TcpListener::bind(SocketAddr::new(address, 0))
                    .await
                    .map_err(|e| io_error(&e))?
            }
        };
        let port = listener.local_addr().map_err(|e| io_error(&e))?.port();
        let url = match address {
            IpAddr::V4(a) => format!("http://{a}:{port}{STREAM_PATH}"),
            IpAddr::V6(a) => format!("http://[{a}]:{port}{STREAM_PATH}"),
        };
        Ok(HttpCarrier { listener, url })
    }
}

impl Carrier for HttpCarrier {
    fn url(&self) -> String {
        self.url.clone()
    }

    fn accept(&mut self) -> Boxed<'_, Option<(Box<dyn Link>, String)>> {
        Box::pin(async move {
            loop {
                if let Ok((socket, peer)) = self.listener.accept().await {
                    let link: Box<dyn Link> = Box::new(HttpLink { socket });
                    return Some((link, peer.to_string()));
                }
            }
        })
    }
}

/// One HTTP connection.
struct HttpLink {
    socket: TcpStream,
}

async fn read_request(socket: &mut TcpStream) -> Result<String, StreamError> {
    let mut data = Vec::new();
    let mut buffer = [0u8; 1024];
    while !data.windows(4).any(|w| w == b"\r\n\r\n") {
        if data.len() > MAX_REQUEST {
            return Err(StreamError::Protocol("request too large".into()));
        }
        let n = socket.read(&mut buffer).await.map_err(|e| io_error(&e))?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buffer[..n]);
    }
    Ok(String::from_utf8_lossy(&data).into_owned())
}

impl Link for HttpLink {
    fn request(&mut self) -> Boxed<'_, Result<Request, StreamError>> {
        Box::pin(async move {
            let text = read_request(&mut self.socket).await?;
            let mut words = text.lines().next().unwrap_or("").split_whitespace();
            let method = match words.next().unwrap_or("") {
                "GET" => Method::Get,
                "HEAD" => Method::Head,
                _ => Method::Other,
            };
            let target = words.next().unwrap_or("").to_string();
            let details = text.lines().skip(1).collect::<Vec<_>>().join(" | ");
            Ok(Request {
                method,
                target,
                details,
            })
        })
    }

    fn reply(&mut self, reply: Reply, mime: &'static str) -> Boxed<'_, Result<(), StreamError>> {
        Box::pin(async move {
            let head = match reply {
                // A range request (`bytes=0-`) is answered as a plain one: the stream has no length.
                Reply::Stream => format!(
                    "HTTP/1.0 200 OK\r\nContent-Type: {mime}\r\nCache-Control: no-cache\r\nAccept-Ranges: none\r\ntransferMode.dlna.org: Streaming\r\ncontentFeatures.dlna.org: {LIVE_FEATURES}\r\nConnection: close\r\n\r\n"
                ),
                Reply::NotFound => {
                    "HTTP/1.0 404 Not Found\r\nConnection: close\r\n\r\n".to_string()
                }
                Reply::Gone => "HTTP/1.0 410 Gone\r\nConnection: close\r\n\r\n".to_string(),
                Reply::NotAllowed => {
                    "HTTP/1.0 405 Method Not Allowed\r\nConnection: close\r\n\r\n".to_string()
                }
            };
            self.socket
                .write_all(head.as_bytes())
                .await
                .map_err(|e| io_error(&e))
        })
    }

    fn io(&mut self) -> &mut dyn Io {
        &mut self.socket
    }
}
