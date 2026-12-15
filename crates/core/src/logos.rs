//! The station logos a renderer is told about. They are the files that `scripts/fetch-logos.py`
//! fetched beforehand and that the web server serves at `/logos/<hash>.jpg`: a renderer never
//! has to reach another site (often https, which many renderers cannot load) for a logo.

use std::net::{IpAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::OnceLock;

struct Server {
    port: u16,
    dir: PathBuf,
}

static SERVER: OnceLock<Server> = OnceLock::new();

/// Tells where the logos are served from: the port of the web server and the folder of the
/// files. Without this, a renderer is given the logo's own address.
pub fn serve(port: u16, dir: PathBuf) {
    let _ = SERVER.set(Server { port, dir });
}

/// The name of the file a logo is kept in (`<hash>.jpg`): the 64-bit FNV-1a hash of the logo's
/// address.
#[must_use]
pub fn file_name(url: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in url.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}.jpg")
}

/// The address a renderer at `renderer` gets for the logo at `url`: our own copy over http when
/// there is one, else none at all, since a renderer that cannot load the logo may refuse the
/// whole stream. When no logos are served (see [`serve`]) the logo's own address stays.
#[must_use]
pub(crate) fn for_renderer(url: Option<&str>, renderer: &str) -> Option<String> {
    let url = url?;
    let Some(server) = SERVER.get() else {
        return Some(url.to_string());
    };
    local_copy(server, url, renderer)
}

/// The address of our own copy of the logo at `url`, as a renderer at `renderer` reaches it.
fn local_copy(server: &Server, url: &str, renderer: &str) -> Option<String> {
    let name = file_name(url);
    if !server.dir.join(&name).is_file() {
        return None;
    }
    let renderer: IpAddr = renderer.parse().ok()?;
    let socket = UdpSocket::bind(if renderer.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    })
    .ok()?;
    socket.connect((renderer, 9)).ok()?;
    let ours = socket.local_addr().ok()?.ip();
    Some(match ours {
        IpAddr::V4(ip) => format!("http://{ip}:{}/logos/{name}", server.port),
        IpAddr::V6(ip) => format!("http://[{ip}]:{}/logos/{name}", server.port),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_logo_keeps_its_own_address_while_no_logos_are_served() {
        assert_eq!(
            for_renderer(Some("https://x/y.png"), "192.168.0.5").as_deref(),
            Some("https://x/y.png")
        );
        assert_eq!(for_renderer(None, "192.168.0.5"), None);
    }

    #[test]
    fn the_file_name_is_a_stable_hash() {
        assert_eq!(file_name("a"), file_name("a"));
        assert_ne!(file_name("a"), file_name("b"));
        assert!(file_name("a").ends_with(".jpg") && file_name("a").len() == 20);
    }

    #[test]
    fn a_logo_is_given_from_our_own_copy_and_not_at_all_when_there_is_none() {
        let dir = std::env::temp_dir().join(format!("logos-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let server = Server {
            port: 8080,
            dir: dir.clone(),
        };
        let url = "https://x/y.png";
        // no copy: the renderer is told nothing, since it may refuse the stream over the logo
        assert_eq!(local_copy(&server, url, "127.0.0.1"), None);
        std::fs::write(dir.join(file_name(url)), b"jpg").unwrap();
        assert_eq!(
            local_copy(&server, url, "127.0.0.1"),
            Some(format!("http://127.0.0.1:8080/logos/{}", file_name(url)))
        );
        // an address that is none
        assert_eq!(local_copy(&server, url, "not an address"), None);
        // an IPv6 speaker is answered with an IPv6 address of ours, when this computer has one
        if let Some(copy) = local_copy(&server, url, "::1") {
            assert_eq!(copy, format!("http://[::1]:8080/logos/{}", file_name(url)));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
