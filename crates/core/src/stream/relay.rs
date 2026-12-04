//! A small server on the local network that serves one converted stream to one renderer.
//!
//! The renderer is given the address of this server instead of the station's. When it connects,
//! the server fetches the station, converts the data on the way through, and passes it on. Only
//! the renderer's own address is served, only under a random path, and only this one station:
//! it is not a proxy for anything else.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::task::{JoinHandle, JoinSet};

use super::StreamError;
use super::client::StreamClient;
use super::flac::FlacRewrapper;

const MAX_REQUEST: usize = 8 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// What is done to the data on its way through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conversion {
    /// Nothing: the relay only gives the renderer a different address to ask.
    Passthrough,
    /// Ogg FLAC becomes plain FLAC, without changing the audio.
    OggFlacToFlac,
}

enum Converter {
    Pass,
    Flac(FlacRewrapper),
}

impl Converter {
    fn new(conversion: Conversion) -> Converter {
        match conversion {
            Conversion::Passthrough => Converter::Pass,
            Conversion::OggFlacToFlac => Converter::Flac(FlacRewrapper::new()),
        }
    }

    fn convert(&mut self, data: &[u8]) -> Result<Vec<u8>, StreamError> {
        match self {
            Converter::Pass => Ok(data.to_vec()),
            Converter::Flac(rewrapper) => rewrapper.push(data),
        }
    }
}

/// A running relay. The server stops when this is dropped.
#[derive(Debug)]
pub struct Relay {
    url: String,
    task: JoinHandle<()>,
}

impl Relay {
    /// Starts serving `source` to the renderer at `renderer`, converted by `conversion` and
    /// labelled `content_type`. The server listens on the address of this machine that faces
    /// the renderer.
    pub async fn start(
        source: &str,
        conversion: Conversion,
        content_type: &str,
        renderer: IpAddr,
    ) -> Result<Relay, StreamError> {
        let client = StreamClient::new()?;
        let local = local_address_towards(renderer).await?;
        let listener = TcpListener::bind(SocketAddr::new(local, 0))
            .await
            .map_err(|e| StreamError::Io(e.kind().to_string()))?;
        let port = listener
            .local_addr()
            .map_err(|e| StreamError::Io(e.kind().to_string()))?
            .port();
        let extension = if content_type.contains("flac") {
            "flac"
        } else {
            "audio"
        };
        let path = format!("/{}.{extension}", random_token());
        let url = format!("http://{local}:{port}{path}");

        let job = Job {
            source: source.to_string(),
            conversion,
            content_type: content_type.to_string(),
            path,
            client,
        };
        let task = tokio::spawn(async move {
            // the connections end with this task: dropping the set aborts them
            let mut connections = JoinSet::new();
            loop {
                let Ok((socket, peer)) = listener.accept().await else {
                    return;
                };
                if peer.ip() != renderer {
                    tracing::debug!(%peer, "relay: refused a connection from another address");
                    continue;
                }
                let job = job.clone();
                connections.spawn(async move {
                    if let Err(error) = serve(socket, &job).await {
                        tracing::debug!(%error, "relay: connection ended");
                    }
                });
                while connections.try_join_next().is_some() {}
            }
        });
        Ok(Relay { url, task })
    }

    /// The address to give the renderer.
    pub fn url(&self) -> &str {
        &self.url
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Clone)]
struct Job {
    source: String,
    conversion: Conversion,
    content_type: String,
    path: String,
    client: StreamClient,
}

/// The address of this machine that the renderer can reach (found by asking the operating
/// system which one it would use; nothing is sent).
async fn local_address_towards(renderer: IpAddr) -> Result<IpAddr, StreamError> {
    let io = |e: std::io::Error| StreamError::Io(e.kind().to_string());
    let bind = if renderer.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let socket = UdpSocket::bind(bind).await.map_err(io)?;
    socket.connect((renderer, 9)).await.map_err(io)?;
    Ok(socket.local_addr().map_err(io)?.ip())
}

fn random_token() -> String {
    let mut token = String::new();
    for _ in 0..2 {
        // each RandomState has its own random keys
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        token.push_str(&format!("{:016x}", hasher.finish()));
    }
    token
}

async fn serve(mut socket: TcpStream, job: &Job) -> Result<(), StreamError> {
    let io = |e: std::io::Error| StreamError::Io(e.kind().to_string());
    let request = tokio::time::timeout(REQUEST_TIMEOUT, read_request(&mut socket))
        .await
        .map_err(|_| StreamError::Timeout)??;
    let mut words = request.lines().next().unwrap_or("").split_whitespace();
    let (method, path) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    if path != job.path {
        socket
            .write_all(b"HTTP/1.0 404 Not Found\r\nConnection: close\r\n\r\n")
            .await
            .map_err(io)?;
        return Ok(());
    }
    let headers = format!(
        "HTTP/1.0 200 OK\r\nContent-Type: {}\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
        job.content_type
    );
    match method {
        "HEAD" => socket.write_all(headers.as_bytes()).await.map_err(io),
        "GET" => {
            let mut upstream = match job.client.get(&job.source).await {
                Ok(upstream) => upstream,
                Err(error) => {
                    let _ = socket
                        .write_all(b"HTTP/1.0 502 Bad Gateway\r\nConnection: close\r\n\r\n")
                        .await;
                    return Err(error);
                }
            };
            socket.write_all(headers.as_bytes()).await.map_err(io)?;
            let mut converter = Converter::new(job.conversion);
            while let Some(chunk) = upstream.chunk().await? {
                let out = converter.convert(&chunk)?;
                if !out.is_empty() {
                    // an error here means the renderer went away
                    socket.write_all(&out).await.map_err(io)?;
                }
            }
            Ok(())
        }
        _ => socket
            .write_all(b"HTTP/1.0 405 Method Not Allowed\r\nConnection: close\r\n\r\n")
            .await
            .map_err(io),
    }
}

async fn read_request(socket: &mut TcpStream) -> Result<String, StreamError> {
    let mut data = Vec::new();
    let mut buffer = [0u8; 1024];
    while !data.windows(4).any(|w| w == b"\r\n\r\n") {
        if data.len() > MAX_REQUEST {
            return Err(StreamError::Protocol("request too large".into()));
        }
        let n = socket
            .read(&mut buffer)
            .await
            .map_err(|e| StreamError::Io(e.kind().to_string()))?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buffer[..n]);
    }
    Ok(String::from_utf8_lossy(&data).into_owned())
}
