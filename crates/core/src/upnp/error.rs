//! Errors of fetching and parsing device descriptions.

/// Why a device description could not be fetched or parsed.
///
/// Messages are short and never contain parts of the document, because the document comes
/// from the network and may be hostile.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DescriptionError {
    /// The location is not an `http` URL.
    #[error("unsupported URL scheme (only http is supported)")]
    UnsupportedScheme,
    /// The location points to a host we do not talk to.
    #[error("the location host is not allowed")]
    HostNotAllowed,
    /// The device did not answer in time.
    #[error("timed out")]
    Timeout,
    /// The connection failed.
    #[error("connection failed: {0}")]
    Connect(String),
    /// The device answered with a status other than 200.
    #[error("HTTP status {0}")]
    Status(u16),
    /// The device answered with a redirect, which is not followed.
    #[error("redirects are not followed")]
    Redirect,
    /// The document is larger than the limit.
    #[error("the document is too large")]
    TooLarge,
    /// Another HTTP problem.
    #[error("HTTP error: {0}")]
    Http(String),
    /// The document is not well-formed XML or not a device description.
    #[error("invalid XML: {0}")]
    InvalidXml(String),
    /// The document has no `<device>`.
    #[error("the document describes no device")]
    MissingDevice,
    /// The root device has no usable `UDN`.
    #[error("the root device has no valid UDN")]
    MissingUdn,
    /// The document exceeds a structural limit (depth, elements, devices).
    #[error("the document is too complex")]
    TooComplex,
}
