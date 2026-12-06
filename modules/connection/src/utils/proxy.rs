//! The hosts a reverse proxy protects, and the URLs on them.
//!
//! A host is kept as browsers send it in `Host`: its name or address in the
//! form the URL standard serializes it (lowercase, IDNA as punycode, IPv6
//! in brackets), and its port unless it is the scheme's default.

use url::{Host, Url};

/// The longest host kept, in bytes: a 253-byte name and a port.
pub const MAX_HOST_LEN: usize = 261;
/// The longest URL a handshake carries, in bytes.
pub const MAX_TARGET_LEN: usize = 2048;

/// A URL on a protected host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostUrl {
    /// As browsers send it in `Host`.
    pub host: String,
    pub url: Url,
}

/// The authority of `url` as browsers send it in `Host`.
fn authority(url: &Url) -> Option<String> {
    let host = url.host_str()?;
    Some(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    })
}

/// Whether `byte` may appear in a host as a proxy forwards it. Excludes
/// everything that ends a URL's authority (`/`, `?`, `#`, `@`, `\`).
const fn is_host_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':' | b'[' | b']')
}

/// Whether an administrator may list `host`: 1–261 bytes, already in the
/// form browsers send in `Host` for both `http` and `https`, so without a
/// port of 80 or 443 (`app.example.com`, `app.example.com:8443`,
/// `[::1]:8080`). Uppercase, Unicode and wildcards are refused.
pub fn is_canonical_host(host: &str) -> bool {
    (1..=MAX_HOST_LEN).contains(&host.len())
        && host
            .bytes()
            .all(|byte| is_host_byte(byte) && !byte.is_ascii_uppercase())
        && ["http", "https"].iter().all(|scheme| {
            Url::parse(&format!("{scheme}://{host}/"))
                .ok()
                .and_then(|url| authority(&url))
                .is_some_and(|parsed| parsed == host)
        })
}

/// The URL a reverse proxy asks about, from its `X-Forwarded-Proto`
/// (`http` or `https`), `X-Forwarded-Host` and `X-Forwarded-Uri` (a path
/// and query); `None` if they don't make one.
pub fn requested_url(proto: &str, host: &str, uri: &str) -> Option<HostUrl> {
    if !matches!(proto, "http" | "https")
        || host.is_empty()
        || !host.bytes().all(is_host_byte)
        || !uri.starts_with('/')
    {
        return None;
    }
    let url = Url::parse(&format!("{proto}://{host}{uri}")).ok()?;
    Some(HostUrl {
        host: authority(&url)?,
        url,
    })
}

/// Whether `host` is the machine itself: `localhost`, a name under it, or
/// a loopback address.
fn is_local(host: Host<&str>) -> bool {
    match host {
        Host::Domain(name) => name == "localhost" || name.ends_with(".localhost"),
        Host::Ipv4(address) => address.is_loopback(),
        Host::Ipv6(address) => address.is_loopback(),
    }
}

/// The URL `rd` names, if a browser may come back to it after a handshake:
/// absolute, at most 2048 bytes, without credentials, and `https`, or
/// `http` on the machine itself (development: the cookie a protected host
/// keeps is `Secure`, which browsers allow there only).
pub fn handshake_target(rd: &str) -> Option<HostUrl> {
    if rd.len() > MAX_TARGET_LEN {
        return None;
    }
    let url = Url::parse(rd).ok()?;
    let secure = match url.scheme() {
        "https" => true,
        "http" => url.host().is_some_and(is_local),
        _ => false,
    };
    if !secure || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    Some(HostUrl {
        host: authority(&url)?,
        url,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_are_listed_as_browsers_send_them() {
        for host in [
            "app.example.com",
            "app.example.com:8443",
            "whoami.localhost:18080",
            "127.0.0.1:8080",
            "[::1]:8080",
            "xn--bcher-kva.example",
            "my_app.internal",
        ] {
            assert!(is_canonical_host(host), "{host}");
        }
        for host in [
            "",
            "App.example.com",
            "app.example.com:443",
            "app.example.com:80",
            "app.example.com/",
            "app.example.com/path",
            "user@app.example.com",
            "*.example.com",
            "bücher.example",
            "[::0001]",
            "1.2.3",
            "app.example.com:99999",
        ] {
            assert!(!is_canonical_host(host), "{host}");
        }
        assert!(!is_canonical_host(&"a".repeat(MAX_HOST_LEN + 1)));
    }

    #[test]
    fn a_forwarded_request_names_its_url_and_canonical_host() {
        let requested = requested_url("https", "App.Example.com:443", "/a/b?c=d").unwrap();
        assert_eq!(requested.host, "app.example.com");
        assert_eq!(requested.url.as_str(), "https://app.example.com/a/b?c=d");
        let local = requested_url("http", "whoami.localhost:18080", "/").unwrap();
        assert_eq!(local.host, "whoami.localhost:18080");
    }

    #[test]
    fn forwarded_values_that_move_the_authority_are_refused() {
        for (proto, host, uri) in [
            ("ftp", "app.example.com", "/"),
            ("https", "", "/"),
            ("https", "evil.example/x", "/"),
            ("https", "evil.example@app.example.com", "/"),
            ("https", "app.example.com?", "/"),
            ("https", "app.example.com", "relative"),
            ("https", "app.example.com", ""),
        ] {
            assert_eq!(
                requested_url(proto, host, uri),
                None,
                "{proto} {host} {uri}"
            );
        }
    }

    #[test]
    fn a_handshake_returns_to_https_or_to_the_machine_itself() {
        let target = handshake_target("https://app.example.com:8443/x?y=1").unwrap();
        assert_eq!(target.host, "app.example.com:8443");
        for local in [
            "http://localhost:8080/",
            "http://whoami.localhost:18080/",
            "http://127.0.0.1/",
            "http://[::1]:3000/",
        ] {
            assert!(handshake_target(local).is_some(), "{local}");
        }
        let too_long = format!("https://app.example.com/{}", "a".repeat(MAX_TARGET_LEN));
        for refused in [
            "http://app.example.com/",
            "http://localhost.example.com/",
            "https://user:pw@app.example.com/",
            "/relative",
            "javascript:alert(1)",
            too_long.as_str(),
        ] {
            assert_eq!(handshake_target(refused), None, "{refused}");
        }
    }
}
