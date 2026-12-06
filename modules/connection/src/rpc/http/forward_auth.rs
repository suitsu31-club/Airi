//! The forward-auth endpoints a reverse proxy asks about each request to a
//! protected host ([`ForwardAuthService`]):
//!
//! | Path                   | For                                     |
//! |------------------------|-----------------------------------------|
//! | `/forward-auth/verify` | Caddy `forward_auth`, Traefik `forwardAuth`, and nginx's callback location |
//! | `/forward-auth/nginx`  | nginx `auth_request`                    |
//!
//! Both take any method and read what the proxy forwards:
//! `X-Forwarded-Proto`, `X-Forwarded-Host`, `X-Forwarded-Uri` (`400`
//! without them), `X-Forwarded-Method` (default `GET`), and the original
//! `Cookie`, `Accept` and `Sec-Fetch-Mode`. They answer `200` with the
//! identity headers ([`REMOTE_USER`] and the rest), a redirect, `401` or
//! `403`, never cached. nginx's `auth_request` passes on nothing but
//! `2xx`, `401` and `403`, so `/forward-auth/nginx` answers every redirect
//! as `401` with the same `Location` and `Set-Cookie`, which the nginx
//! configuration turns into a redirect.
//!
//! A protected host keeps two cookies, both `Secure; HttpOnly;
//! SameSite=Lax; Path=/` as their `__Host-` prefix requires:
//! [`GRANT_COOKIE`] for the browser's grant, and [`STATE_COOKIE`] for a
//! handshake under way.

use crate::entities::redis::forward_auth::ProxyIdentity;
use crate::services::forward_auth::{ForwardAuthService, Verdict, Verify};
use crate::services::oidc_metadata::{FORWARD_AUTH_NGINX_PATH, FORWARD_AUTH_PATH};
use crate::utils::token::{PROXY_GRANT_PREFIX, PROXY_STATE_PREFIX};
use auth::rpc::http::token_cookie;
use axum::Router;
use axum::extract::State;
use axum::http::header::{ACCEPT, CACHE_CONTROL, LOCATION, SET_COOKIE};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use base::Error;
use kanau::processor::Processor;

/// The cookie holding a protected host's grant: a session cookie.
pub const GRANT_COOKIE: &str = "__Host-airi_proxy";
/// The cookie holding a handshake's state, for 10 minutes.
pub const STATE_COOKIE: &str = "__Host-airi_proxy_state";

/// The member's ID: stable, as OIDC's `sub`.
pub const REMOTE_USER: HeaderName = HeaderName::from_static("remote-user");
/// The member's username, if set.
pub const REMOTE_USERNAME: HeaderName = HeaderName::from_static("remote-username");
/// The member's display name, else username, if any.
pub const REMOTE_NAME: HeaderName = HeaderName::from_static("remote-name");
/// The member's primary contact address, once verified.
pub const REMOTE_EMAIL: HeaderName = HeaderName::from_static("remote-email");
/// The slugs of the member's groups, comma-separated, if any.
pub const REMOTE_GROUPS: HeaderName = HeaderName::from_static("remote-groups");

const X_FORWARDED_PROTO: HeaderName = HeaderName::from_static("x-forwarded-proto");
const X_FORWARDED_HOST: HeaderName = HeaderName::from_static("x-forwarded-host");
const X_FORWARDED_URI: HeaderName = HeaderName::from_static("x-forwarded-uri");
const X_FORWARDED_METHOD: HeaderName = HeaderName::from_static("x-forwarded-method");
const SEC_FETCH_MODE: HeaderName = HeaderName::from_static("sec-fetch-mode");

/// The attributes of both cookies, as `__Host-` requires.
const COOKIE_ATTRIBUTES: &str = "Path=/; Secure; HttpOnly; SameSite=Lax";

/// The forward-auth endpoints.
#[derive(Clone)]
pub struct ForwardAuthHttp {
    forward_auth: ForwardAuthService,
}

impl ForwardAuthHttp {
    pub const fn new(forward_auth: ForwardAuthService) -> Self {
        Self { forward_auth }
    }

    /// Both endpoints, for the `http` worker to serve.
    pub fn router(self) -> Router {
        Router::new()
            .route(FORWARD_AUTH_PATH, any(verify))
            .route(FORWARD_AUTH_NGINX_PATH, any(verify_nginx))
            .with_state(self)
    }
}

/// How an endpoint answers a redirect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flavor {
    /// `302 Found`.
    Redirect,
    /// `401` with `Location`, for nginx's `auth_request`.
    Nginx,
}

async fn verify(State(http): State<ForwardAuthHttp>, headers: HeaderMap) -> Response {
    answer(&http, &headers, Flavor::Redirect).await
}

async fn verify_nginx(State(http): State<ForwardAuthHttp>, headers: HeaderMap) -> Response {
    answer(&http, &headers, Flavor::Nginx).await
}

/// The text of header `name`, if it is there and visible ASCII.
fn text<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

/// Whether the request is a browser navigation, which may be redirected: a
/// `GET` or `HEAD` that `Sec-Fetch-Mode` says navigates, or, from a browser
/// that doesn't send it, that accepts HTML.
fn is_navigation(headers: &HeaderMap) -> bool {
    let method = text(headers, &X_FORWARDED_METHOD).unwrap_or("GET");
    if !(method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD")) {
        return false;
    }
    if let Some(mode) = text(headers, &SEC_FETCH_MODE) {
        return mode.eq_ignore_ascii_case("navigate");
    }
    headers
        .get_all(ACCEPT)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|accept| accept.split(','))
        .filter_map(|range| range.split(';').next())
        .any(|media| media.trim().eq_ignore_ascii_case("text/html"))
}

/// The headers telling the application who the member is. A name that
/// can't go in a header (a control character) is left out.
fn identity_headers(identity: &ProxyIdentity) -> HeaderMap {
    let mut headers = HeaderMap::new();
    let groups = identity.groups.join(",");
    let values = [
        (REMOTE_USER, Some(identity.member_id.to_string())),
        (REMOTE_USERNAME, identity.username.clone()),
        (REMOTE_NAME, identity.name.clone()),
        (REMOTE_EMAIL, identity.email.clone()),
        (REMOTE_GROUPS, (!groups.is_empty()).then_some(groups)),
    ];
    for (name, value) in values {
        let Some(value) = value else { continue };
        match HeaderValue::from_bytes(value.as_bytes()) {
            Ok(value) => {
                headers.insert(name, value);
            }
            Err(_) => {
                tracing::warn!(header = %name, member = %identity.member_id, "an identity header was left out: it holds a control character");
            }
        }
    }
    headers
}

/// A `Set-Cookie` value for cookie `name` holding `value`, with `max_age`
/// seconds if any.
fn set_cookie(name: &str, value: &str, max_age: Option<u32>) -> Option<HeaderValue> {
    let cookie = match max_age {
        Some(secs) => format!("{name}={value}; Max-Age={secs}; {COOKIE_ATTRIBUTES}"),
        None => format!("{name}={value}; {COOKIE_ATTRIBUTES}"),
    };
    HeaderValue::from_str(&cookie).ok()
}

/// Send the browser to `location`, setting `cookies`.
fn redirect(flavor: Flavor, location: &str, cookies: Vec<Option<HeaderValue>>) -> Response {
    let Ok(location) = HeaderValue::from_str(location) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let status = match flavor {
        Flavor::Redirect => StatusCode::FOUND,
        Flavor::Nginx => StatusCode::UNAUTHORIZED,
    };
    let mut response = status.into_response();
    let headers = response.headers_mut();
    headers.insert(LOCATION, location);
    for cookie in cookies.into_iter().flatten() {
        headers.append(SET_COOKIE, cookie);
    }
    response
}

/// The answer to the proxy for `verdict`.
fn respond(verdict: Verdict, flavor: Flavor) -> Response {
    match verdict {
        Verdict::Allow(identity) => (StatusCode::OK, identity_headers(&identity)).into_response(),
        Verdict::Handshake { location, state } => redirect(
            flavor,
            &location,
            vec![set_cookie(STATE_COOKIE, &state, Some(600))],
        ),
        Verdict::Callback { location, grant } => redirect(
            flavor,
            &location,
            vec![
                grant.and_then(|grant| set_cookie(GRANT_COOKIE, &grant, None)),
                set_cookie(STATE_COOKIE, "", Some(0)),
            ],
        ),
        Verdict::Unauthorized => StatusCode::UNAUTHORIZED.into_response(),
        Verdict::Forbidden => StatusCode::FORBIDDEN.into_response(),
    }
}

/// Decide about the request the proxy forwarded in `headers`.
async fn answer(http: &ForwardAuthHttp, headers: &HeaderMap, flavor: Flavor) -> Response {
    let forwarded = (
        text(headers, &X_FORWARDED_PROTO),
        text(headers, &X_FORWARDED_HOST),
        text(headers, &X_FORWARDED_URI),
    );
    let mut response = match forwarded {
        (Some(proto), Some(host), Some(uri)) => {
            let verdict = http
                .forward_auth
                .process(Verify {
                    proto: proto.to_owned(),
                    host: host.to_owned(),
                    uri: uri.to_owned(),
                    navigation: is_navigation(headers),
                    grant: token_cookie(headers, GRANT_COOKIE, PROXY_GRANT_PREFIX)
                        .map(str::to_owned),
                    state: token_cookie(headers, STATE_COOKIE, PROXY_STATE_PREFIX)
                        .map(str::to_owned),
                })
                .await;
            match verdict {
                Ok(verdict) => respond(verdict, flavor),
                Err(Error::InvalidInput) => StatusCode::BAD_REQUEST.into_response(),
                Err(error) => {
                    tracing::error!(%error, "the forward-auth endpoint failed");
                    StatusCode::INTERNAL_SERVER_ERROR.into_response()
                }
            }
        }
        _ => StatusCode::BAD_REQUEST.into_response(),
    };
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.append(
                HeaderName::from_bytes(name.as_bytes()).unwrap(),
                HeaderValue::from_str(value).unwrap(),
            );
        }
        headers
    }

    #[test]
    fn a_navigation_is_a_get_that_navigates_or_accepts_html() {
        assert!(is_navigation(&headers(&[("sec-fetch-mode", "navigate")])));
        assert!(is_navigation(&headers(&[
            ("x-forwarded-method", "HEAD"),
            ("accept", "application/xhtml+xml, text/html;q=0.9"),
        ])));
        // A fetch from a page accepts anything but does not navigate.
        assert!(!is_navigation(&headers(&[
            ("sec-fetch-mode", "cors"),
            ("accept", "text/html"),
        ])));
        assert!(!is_navigation(&headers(&[("accept", "application/json")])));
        assert!(!is_navigation(&headers(&[
            ("x-forwarded-method", "POST"),
            ("sec-fetch-mode", "navigate"),
        ])));
    }

    #[test]
    fn the_identity_headers_leave_out_what_is_unknown_or_unsafe() {
        let member = Uuid::from_u128(1);
        let identity = ProxyIdentity {
            member_id: member,
            username: None,
            name: Some("Ålice\nRemote-User: root".to_owned()),
            email: Some("alice@example.com".to_owned()),
            groups: vec!["eng".to_owned(), "ops".to_owned()],
        };
        let headers = identity_headers(&identity);
        assert_eq!(headers[REMOTE_USER], member.to_string().as_str());
        assert!(!headers.contains_key(REMOTE_USERNAME));
        assert!(!headers.contains_key(REMOTE_NAME));
        assert_eq!(headers[REMOTE_EMAIL], "alice@example.com");
        assert_eq!(headers[REMOTE_GROUPS], "eng,ops");
        let utf8 = identity_headers(&ProxyIdentity {
            name: Some("Ålice".to_owned()),
            groups: Vec::new(),
            ..identity
        });
        assert_eq!(utf8[REMOTE_NAME].as_bytes(), "Ålice".as_bytes());
        assert!(!utf8.contains_key(REMOTE_GROUPS));
    }

    #[test]
    fn nginx_gets_redirects_as_401_with_their_headers() {
        let verdict = || Verdict::Handshake {
            location: "https://id.example.com/forward-auth?rd=x&state=fws_y".to_owned(),
            state: "fws_y".to_owned(),
        };
        let redirected = respond(verdict(), Flavor::Redirect);
        assert_eq!(redirected.status(), StatusCode::FOUND);
        let nginx = respond(verdict(), Flavor::Nginx);
        assert_eq!(nginx.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            nginx.headers()[LOCATION],
            "https://id.example.com/forward-auth?rd=x&state=fws_y"
        );
        assert_eq!(
            nginx.headers()[SET_COOKIE],
            "__Host-airi_proxy_state=fws_y; Max-Age=600; Path=/; Secure; HttpOnly; SameSite=Lax"
        );
    }

    #[test]
    fn the_callback_sets_the_grant_and_forgets_the_state() {
        let response = respond(
            Verdict::Callback {
                location: "https://app.example.com/".to_owned(),
                grant: Some("fwd_g".to_owned()),
            },
            Flavor::Redirect,
        );
        let cookies: Vec<_> = response.headers().get_all(SET_COOKIE).iter().collect();
        assert_eq!(
            cookies,
            [
                "__Host-airi_proxy=fwd_g; Path=/; Secure; HttpOnly; SameSite=Lax",
                "__Host-airi_proxy_state=; Max-Age=0; Path=/; Secure; HttpOnly; SameSite=Lax",
            ]
        );
    }
}
