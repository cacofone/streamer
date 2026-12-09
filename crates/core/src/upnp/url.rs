//! Resolving the URLs of a device description, and the host policy.
//!
//! This is the main protection against a hostile device on the local network (server-side
//! request forgery): a device must not be able to make us send requests to other machines or to
//! services on this one. The rules:
//!
//! 1. The `LOCATION` host must be the IPv4 address the SSDP packet came from
//!    (`check_location`). Hostnames, IPv6 literals and credentials in the URL are refused.
//! 2. `<URLBase>` is used for relative references only when it is a valid `http` URL on the
//!    same host as the location (`base_url`); otherwise the location is the base.
//! 3. Every URL taken from the document (control, SCPD, events, icons, presentation) must end up
//!    on the same host as the location, with any port ([`resolve`]).

use std::net::Ipv4Addr;

use url::{Host, Url};

use super::error::DescriptionError;

/// The longest URL accepted.
pub(crate) const MAX_URL_LEN: usize = 2048;

/// Whether an address belongs to a local network: private (`10/8`, `172.16/12`, `192.168/16`),
/// link-local (`169.254/16`), loopback, or carrier-grade NAT (`100.64/10`).
pub fn is_local_address(address: Ipv4Addr) -> bool {
    let [a, b, ..] = address.octets();
    address.is_private()
        || address.is_link_local()
        || address.is_loopback()
        || (a == 100 && (64..=127).contains(&b))
}

/// Checks a `LOCATION` value from an SSDP packet and returns it parsed.
///
/// The host must be an IPv4 address equal to `expected_address` (the sender of the packet), the
/// scheme `http`, and there must be no user name or password. With `allow_mismatch`, a different
/// host is accepted if it is a local address (some devices announce the address of another
/// interface); a public one never is.
pub(crate) fn check_location(
    location: &str,
    expected_address: &str,
    allow_mismatch: bool,
) -> Result<Url, DescriptionError> {
    let cleaned: String = location.chars().filter(|c| !c.is_control()).collect();
    let url = Url::parse(cleaned.trim()).map_err(|_| DescriptionError::UnsupportedScheme)?;
    if url.scheme() != "http" {
        return Err(DescriptionError::UnsupportedScheme);
    }
    if has_credentials(&url) || url.as_str().len() > MAX_URL_LEN {
        return Err(DescriptionError::HostNotAllowed);
    }
    let Some(Host::Ipv4(host)) = url.host() else {
        return Err(DescriptionError::HostNotAllowed);
    };
    let expected: Option<Ipv4Addr> = expected_address.trim().parse().ok();
    if expected == Some(host) || (allow_mismatch && is_local_address(host)) {
        Ok(url)
    } else {
        Err(DescriptionError::HostNotAllowed)
    }
}

fn has_credentials(url: &Url) -> bool {
    !url.username().is_empty() || url.password().is_some()
}

/// Joins `value` onto `base` and returns the result only if it is an `http` URL without
/// credentials on the same host as `location` (any port). Empty, over-long and unparsable values
/// give `None`. Control characters are removed first, as everywhere else in the parser.
pub fn resolve(location: &Url, base: &Url, value: &str) -> Option<Url> {
    let cleaned: String = value.chars().filter(|c| !c.is_control()).collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() || cleaned.len() > MAX_URL_LEN {
        return None;
    }
    let url = base.join(cleaned).ok()?;
    let allowed = url.scheme() == "http"
        && !has_credentials(&url)
        && url.host().is_some()
        && url.host() == location.host();
    allowed.then_some(url)
}

/// The base URL for relative references: `URLBase` when it is a valid `http` URL on the
/// location's host, otherwise the location itself.
pub(crate) fn base_url(location: &Url, url_base: Option<&str>) -> Url {
    url_base
        .and_then(|value| resolve(location, location, value))
        .unwrap_or_else(|| location.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loc() -> Url {
        Url::parse("http://192.0.2.20:49152/desc/root.xml").unwrap()
    }

    fn get(value: &str) -> Option<String> {
        let location = loc();
        resolve(&location, &location, value).map(String::from)
    }

    #[test]
    fn relative_references_resolve_against_the_base() {
        assert_eq!(get("/a/b").as_deref(), Some("http://192.0.2.20:49152/a/b"));
        assert_eq!(
            get("a/b").as_deref(),
            Some("http://192.0.2.20:49152/desc/a/b")
        );
        assert_eq!(get("../x").as_deref(), Some("http://192.0.2.20:49152/x"));
        assert_eq!(
            get("  /pad \n").as_deref(),
            Some("http://192.0.2.20:49152/pad")
        );
        assert_eq!(
            get("?x=1").as_deref(),
            Some("http://192.0.2.20:49152/desc/root.xml?x=1")
        );
    }

    #[test]
    fn the_same_host_on_another_port_is_fine() {
        assert_eq!(
            get("http://192.0.2.20:8080/x").as_deref(),
            Some("http://192.0.2.20:8080/x")
        );
        assert_eq!(
            get("http://192.0.2.20/x").as_deref(),
            Some("http://192.0.2.20/x")
        );
    }

    #[test]
    fn other_hosts_schemes_and_credentials_are_refused() {
        for value in [
            "",
            "   ",
            "//192.0.2.99/x",
            "http://192.0.2.99/x",
            "http://localhost/x",
            "http://127.0.0.1/x",
            "http://example.com/x",
            "http://user:pw@192.0.2.20/x",
            "http://user@192.0.2.20/x",
            "https://192.0.2.20/x",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "ftp://192.0.2.20/x",
            "data:text/plain,hi",
            "http://",
            "http://[::1]/x",
        ] {
            assert_eq!(get(value), None, "{value:?}");
        }
        assert_eq!(get(&format!("/{}", "a".repeat(MAX_URL_LEN))), None);
    }

    #[test]
    fn obfuscated_spellings_of_another_host_are_still_another_host() {
        // The URL parser normalizes these to 127.0.0.1 / 192.0.2.99 before we compare.
        for value in [
            "http://2130706433/x",
            "http://0x7f.1/x",
            "http://0177.0.0.1/x",
            "http://192.0.2.20.evil.test/x",
        ] {
            assert_eq!(get(value), None, "{value:?}");
        }
        // and a spelling of our own host is our own host
        assert_eq!(
            get("http://0300.0.02.024:81/x").as_deref(),
            Some("http://192.0.2.20:81/x")
        );
    }

    #[test]
    fn url_base_is_used_only_when_valid_and_on_the_same_host() {
        let location = loc();
        assert_eq!(
            base_url(&location, Some("http://192.0.2.20:80/")).as_str(),
            "http://192.0.2.20/"
        );
        assert_eq!(base_url(&location, Some("http://192.0.2.99/")), location);
        assert_eq!(base_url(&location, Some("http://0.0.0.0:49152/")), location);
        assert_eq!(base_url(&location, Some("")), location);
        assert_eq!(base_url(&location, Some("ftp://x/")), location);
        assert_eq!(
            base_url(&location, Some("http://u:p@192.0.2.20/")),
            location
        );
        assert_eq!(base_url(&location, None), location);
    }

    #[test]
    fn local_addresses() {
        let local = [
            "10.0.0.1",
            "10.255.255.255",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.0.1",
            "169.254.1.1",
            "127.0.0.1",
            "100.64.0.1",
            "100.127.255.254",
        ];
        let public = [
            "8.8.8.8",
            "1.1.1.1",
            "172.15.255.255",
            "172.32.0.1",
            "100.63.255.255",
            "100.128.0.0",
            "192.169.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
        ];
        for a in local {
            assert!(is_local_address(a.parse().unwrap()), "{a}");
        }
        for a in public {
            assert!(!is_local_address(a.parse().unwrap()), "{a}");
        }
    }

    #[test]
    fn locations_must_be_the_announcing_address() {
        let ok = |location: &str, from: &str, allow: bool| check_location(location, from, allow);
        assert!(ok("http://192.168.0.9:60006/d.xml", "192.168.0.9", false).is_ok());
        assert!(ok("  http://192.168.0.9/d.xml\r\n", "192.168.0.9", false).is_ok());
        assert_eq!(
            ok("https://192.168.0.9/d.xml", "192.168.0.9", false),
            Err(DescriptionError::UnsupportedScheme)
        );
        assert_eq!(
            ok("ftp://192.168.0.9/d.xml", "192.168.0.9", false),
            Err(DescriptionError::UnsupportedScheme)
        );
        assert_eq!(
            ok("not a url", "192.168.0.9", false),
            Err(DescriptionError::UnsupportedScheme)
        );
        for bad in [
            "http://printer.local/d.xml",
            "http://localhost/d.xml",
            "http://[::1]/d.xml",
            "http://[fe80::1]:80/d.xml",
            "http://user:pw@192.168.0.9/d.xml",
            "http://user@192.168.0.9/d.xml",
            "http://192.168.0.10/d.xml",
            "http://8.8.8.8/d.xml",
        ] {
            assert_eq!(
                ok(bad, "192.168.0.9", false),
                Err(DescriptionError::HostNotAllowed),
                "{bad}"
            );
        }
        // an unreadable expected address never matches
        assert_eq!(
            ok("http://192.168.0.9/d.xml", "", false),
            Err(DescriptionError::HostNotAllowed)
        );
        assert_eq!(
            ok("http://192.168.0.9/d.xml", "fe80::1", false),
            Err(DescriptionError::HostNotAllowed)
        );
    }

    #[test]
    fn the_override_accepts_local_hosts_only() {
        let ok = |location: &str| check_location(location, "192.168.0.9", true);
        assert!(ok("http://192.168.0.10/d.xml").is_ok());
        assert!(ok("http://10.1.2.3/d.xml").is_ok());
        assert!(ok("http://100.64.1.1/d.xml").is_ok());
        assert!(ok("http://127.0.0.1/d.xml").is_ok());
        assert_eq!(
            ok("http://8.8.8.8/d.xml"),
            Err(DescriptionError::HostNotAllowed)
        );
        assert_eq!(
            ok("http://100.128.0.1/d.xml"),
            Err(DescriptionError::HostNotAllowed)
        );
        // the override never allows hostnames, IPv6 or credentials
        assert_eq!(
            ok("http://printer.local/d.xml"),
            Err(DescriptionError::HostNotAllowed)
        );
        assert_eq!(
            ok("http://[fd00::1]/d.xml"),
            Err(DescriptionError::HostNotAllowed)
        );
        assert_eq!(
            ok("http://u:p@192.168.0.10/d.xml"),
            Err(DescriptionError::HostNotAllowed)
        );
    }
}
