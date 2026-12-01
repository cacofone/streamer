//! Fetching device descriptions with limits on size, time and parallelism.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Semaphore;

use super::error::DescriptionError;
use super::http::{HttpClient, RequestOptions};
use super::parse::{MAX_DOCUMENT_BYTES, parse_description};
use super::types::DeviceDescription;
use super::url::check_location;
use crate::ssdp::message::default_user_agent;

/// Limits for fetching descriptions.
#[derive(Debug, Clone)]
pub struct FetchConfig {
    /// How long connecting may take. Default 3 s.
    pub connect_timeout: Duration,
    /// How long the whole request may take, including the body. Default 5 s.
    pub total_timeout: Duration,
    /// The largest document accepted. Default 1 MiB, which is also the most the parser takes.
    pub max_body_bytes: usize,
    /// How many fetches run at once; others wait. Default 4, minimum 1.
    pub max_concurrent: usize,
    /// Accept a `LOCATION` host other than the sender's address if it is a local address.
    /// Default off.
    pub allow_location_host_mismatch: bool,
}

impl Default for FetchConfig {
    fn default() -> FetchConfig {
        FetchConfig {
            connect_timeout: Duration::from_secs(3),
            total_timeout: Duration::from_secs(5),
            max_body_bytes: MAX_DOCUMENT_BYTES,
            max_concurrent: 4,
            allow_location_host_mismatch: false,
        }
    }
}

/// Fetches and parses device descriptions. Cheap to clone; clones share the concurrency limit.
#[derive(Debug, Clone)]
pub struct DescriptionClient {
    http: HttpClient,
    config: FetchConfig,
    permits: Arc<Semaphore>,
    user_agent: Arc<str>,
}

impl DescriptionClient {
    /// Creates a client.
    pub fn new(config: FetchConfig) -> Result<DescriptionClient, DescriptionError> {
        let permits = Arc::new(Semaphore::new(config.max_concurrent.max(1)));
        Ok(DescriptionClient {
            http: HttpClient::new(config.connect_timeout),
            config,
            permits,
            user_agent: default_user_agent().into(),
        })
    }

    /// Fetches the description at `location`.
    ///
    /// `expected_address` is the address the SSDP packet came from. The location is checked
    /// against it (see [`check_location`]) **before** anything is sent. Only `http` is
    /// supported, redirects are not followed, and the document may not exceed the size limit.
    pub async fn fetch(
        &self,
        location: &str,
        expected_address: &str,
    ) -> Result<DeviceDescription, DescriptionError> {
        let url = check_location(
            location,
            expected_address,
            self.config.allow_location_host_mismatch,
        )?;
        let _permit = self
            .permits
            .acquire()
            .await
            .map_err(|_| DescriptionError::Http("client closed".to_string()))?;
        let options = RequestOptions {
            total_timeout: self.config.total_timeout,
            max_body_bytes: self.config.max_body_bytes.min(MAX_DOCUMENT_BYTES),
            read_error_bodies: false,
        };
        let response = self
            .http
            .request(
                "GET",
                &url,
                &[
                    ("user-agent", &self.user_agent),
                    ("accept", "text/xml, application/xml, */*"),
                ],
                Vec::new(),
                &options,
            )
            .await?;
        match response.status {
            200 => parse_description(&response.body, &url),
            300..=399 => Err(DescriptionError::Redirect),
            status => Err(DescriptionError::Status(status)),
        }
    }
}
