//! The `edge` listener: authentication of the web server, and the end user
//! it forwards.
//!
//! `edge` services state facts no ordinary client may state ("this browser
//! holds this session", "this person approved this consent"). Only the web
//! server may call them, so `app-server` serves them on a listener of their
//! own and puts [`EdgeAuth`] in front of every call on it.
//!
//! The web server sends this metadata:
//!
//! | Key                   | Value                                                         |
//! |-----------------------|---------------------------------------------------------------|
//! | `x-edge-secret`       | the secret both processes are configured with; always         |
//! | `x-client-ip`         | the end user's IP address, when the call is made for one      |
//! | `x-client-user-agent` | the end user's `User-Agent`, when the call is made for one    |
//!
//! `authorization` is left to the end user's own credential.
//!
//! [`EdgeAuth`] is the only reader of the forwarded keys, and handlers get
//! them from [`client`]. On any other listener nothing reads them and
//! [`client`] fails, so no client can state its own address.
//!
//! `base`'s own `edge` services (`app.base.edge`):
//!
//! - [`SiteRpc`] — `SiteService`: the site's name, description and web
//!   origin.

mod site;

pub use site::SiteRpc;

use std::net::IpAddr;
use tonic::metadata::MetadataMap;
use tonic::service::Interceptor;
use tonic::{Request, Status};

/// Metadata key of the secret the web server presents.
pub const SECRET_METADATA: &str = "x-edge-secret";
/// Metadata key of the end user's IP address.
pub const CLIENT_IP_METADATA: &str = "x-client-ip";
/// Metadata key of the end user's `User-Agent`.
pub const CLIENT_USER_AGENT_METADATA: &str = "x-client-user-agent";

/// The shortest secret [`EdgeAuth`] accepts, in bytes.
pub const MIN_SECRET_LEN: usize = 32;

/// The end user an `edge` call is made for, as the web server saw them.
/// Both fields are `None` when the web server calls on its own behalf.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClientInfo {
    /// An IPv4 address mapped into IPv6 (`::ffff:203.0.113.7`) is given as
    /// IPv4, so one client has one address.
    pub ip: Option<IpAddr>,
    /// As sent by the browser: unbounded and unverified.
    pub user_agent: Option<String>,
}

/// The secret cannot authenticate the web server: it is shorter than
/// [`MIN_SECRET_LEN`], or it could not be sent as metadata unchanged.
#[derive(Debug, thiserror::Error)]
#[error(
    "the edge secret must be at least {min} printable ASCII characters, without spaces",
    min = MIN_SECRET_LEN
)]
pub struct InvalidEdgeSecret;

/// The interceptor of the edge listener. A call passes only with the secret
/// in [`SECRET_METADATA`]; anything else is `UNAUTHENTICATED`. A call that
/// passes loses the secret and gains the [`ClientInfo`] the web server
/// forwarded.
#[derive(Clone)]
pub struct EdgeAuth {
    /// BLAKE3 of the secret. `blake3::Hash` compares in constant time, and
    /// comparing hashes hides the secret's length as well.
    secret: blake3::Hash,
}

impl EdgeAuth {
    pub fn new(secret: &str) -> Result<Self, InvalidEdgeSecret> {
        if secret.len() < MIN_SECRET_LEN || !secret.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(InvalidEdgeSecret);
        }
        Ok(Self {
            secret: blake3::hash(secret.as_bytes()),
        })
    }
}

impl Interceptor for EdgeAuth {
    fn call(&mut self, mut request: Request<()>) -> Result<Request<()>, Status> {
        // Removed, so that no handler and no log sees it.
        let presented = request.metadata_mut().remove(SECRET_METADATA);
        let is_web_server =
            presented.is_some_and(|secret| blake3::hash(secret.as_bytes()) == self.secret);
        if !is_web_server {
            return Err(Status::unauthenticated("not the web server"));
        }
        let client = forwarded_client(request.metadata())?;
        request.extensions_mut().insert(client);
        Ok(request)
    }
}

/// An address that does not parse is the web server's bug and fails the call
/// (`INVALID_ARGUMENT`): dropping it would silently merge every client into
/// one. The user agent is informational and is read lossily.
fn forwarded_client(metadata: &MetadataMap) -> Result<ClientInfo, Status> {
    let ip = metadata
        .get(CLIENT_IP_METADATA)
        .map(|value| {
            value
                .to_str()
                .ok()
                .and_then(|ip| ip.parse::<IpAddr>().ok())
                .map(|ip| ip.to_canonical())
                .ok_or_else(|| Status::invalid_argument("x-client-ip is not an IP address"))
        })
        .transpose()?;
    let user_agent = metadata
        .get(CLIENT_USER_AGENT_METADATA)
        .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned());
    Ok(ClientInfo { ip, user_agent })
}

/// The end user behind an `edge` call. `UNAUTHENTICATED` when the call did
/// not pass [`EdgeAuth`]: the service is mounted on another listener, where
/// nobody is trusted to state a client address.
pub fn client<T>(request: &Request<T>) -> Result<&ClientInfo, Status> {
    request
        .extensions()
        .get::<ClientInfo>()
        .ok_or_else(|| Status::unauthenticated("not called through the edge listener"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    use tonic::Code;

    const SECRET: &str = "0123456789abcdef0123456789abcdef";

    fn request(metadata: &[(&'static str, &str)]) -> Request<()> {
        let mut request = Request::new(());
        for &(key, value) in metadata {
            request.metadata_mut().insert(key, value.parse().unwrap());
        }
        request
    }

    fn intercept(metadata: &[(&'static str, &str)]) -> Result<Request<()>, Status> {
        EdgeAuth::new(SECRET).unwrap().call(request(metadata))
    }

    #[test]
    fn a_call_without_the_secret_is_unauthenticated() {
        let attempts: [&[(&'static str, &str)]; 4] = [
            &[],
            &[(SECRET_METADATA, "0123456789abcdef0123456789abcdeX")],
            &[(SECRET_METADATA, "0123456789abcdef")],
            // The secret under the key of the end user's credential.
            &[("authorization", SECRET)],
        ];
        for metadata in attempts {
            assert_eq!(
                intercept(metadata).unwrap_err().code(),
                Code::Unauthenticated,
                "{metadata:?}"
            );
        }
    }

    #[test]
    fn the_web_server_passes_and_its_secret_is_dropped() {
        let request = intercept(&[
            (SECRET_METADATA, SECRET),
            (CLIENT_IP_METADATA, "::ffff:203.0.113.7"),
            (
                CLIENT_USER_AGENT_METADATA,
                "Mozilla/5.0 (X11; Linux x86_64)",
            ),
        ])
        .unwrap();

        assert!(request.metadata().get(SECRET_METADATA).is_none());
        assert_eq!(
            client(&request).unwrap(),
            &ClientInfo {
                ip: Some(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7))),
                user_agent: Some("Mozilla/5.0 (X11; Linux x86_64)".to_owned()),
            }
        );
    }

    #[test]
    fn a_call_on_the_web_servers_own_behalf_has_no_client() {
        let request = intercept(&[(SECRET_METADATA, SECRET)]).unwrap();
        assert_eq!(client(&request).unwrap(), &ClientInfo::default());
    }

    #[test]
    fn a_client_address_that_does_not_parse_fails_the_call() {
        let status = intercept(&[
            (SECRET_METADATA, SECRET),
            (CLIENT_IP_METADATA, "203.0.113.7, 10.0.0.1"),
        ])
        .unwrap_err();
        assert_eq!(status.code(), Code::InvalidArgument);
    }

    #[test]
    fn forwarded_metadata_is_not_trusted_off_the_edge_listener() {
        let request = request(&[(CLIENT_IP_METADATA, "203.0.113.7")]);
        assert_eq!(client(&request).unwrap_err().code(), Code::Unauthenticated);
    }

    #[test]
    fn a_secret_that_is_short_or_cannot_be_sent_unchanged_is_refused() {
        assert!(EdgeAuth::new("0123456789abcdef").is_err());
        assert!(EdgeAuth::new("0123456789abcdef 0123456789abcdef").is_err());
        assert!(EdgeAuth::new("0123456789abcdef0123456789abcdef\n").is_err());
    }
}
