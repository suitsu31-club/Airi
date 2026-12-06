//! The public HTTP side of `auth`: the cookies a browser carries to the
//! public HTTP endpoints, and the endpoints `auth` serves itself
//! ([`UpstreamHttp`]: the upstream providers' callback).
//!
//! `auth` owns the cookies' names and formats. Both hold a token (a prefix
//! and 43 base64url characters), and both have the attributes `HttpOnly;
//! Secure; SameSite=Lax; Path=/`, without `Domain`, as the `__Host-` prefix
//! requires. The web server sets them; Rust reads them, and clears the
//! binding cookie once its callback has used it.
//!
//! - [`SESSION_COOKIE`]: the session token, set when a sign-in completes,
//!   read by `connection`'s `/authorize` ([`session_token`]);
//! - [`UPSTREAM_BINDING_COOKIE`]: an upstream authorization's browser
//!   binding, set when one begins (`Max-Age=600`), read by the callback
//!   ([`upstream_binding`]).
//!
//! [`token_cookie`] reads a cookie of this shape; other modules use it for
//! the token cookies they own.

mod upstream;

pub use upstream::UpstreamHttp;

use crate::utils::token::{SESSION_PREFIX, UPSTREAM_BINDING_PREFIX};
use axum::http::HeaderMap;
use axum::http::header::COOKIE;

/// The name of the session cookie.
pub const SESSION_COOKIE: &str = "__Host-airi_session";

/// The name of the cookie binding an upstream authorization to the browser
/// that began it, as a literal for [`CLEAR_UPSTREAM_BINDING`].
macro_rules! upstream_binding_cookie {
    () => {
        "__Host-airi_upstream"
    };
}

/// The name of the cookie binding an upstream authorization to the browser
/// that began it.
pub const UPSTREAM_BINDING_COOKIE: &str = upstream_binding_cookie!();

/// The `Set-Cookie` value that removes [`UPSTREAM_BINDING_COOKIE`].
const CLEAR_UPSTREAM_BINDING: &str = concat!(
    upstream_binding_cookie!(),
    "=; Max-Age=0; Path=/; Secure; HttpOnly; SameSite=Lax"
);

/// The length of a token: its prefix and 43 base64url characters.
const fn token_len(prefix: &str) -> usize {
    prefix.len().saturating_add(43)
}

/// The value of the first cookie `name` in `headers` that holds a token
/// with `prefix`; `None` if there is none. Every `Cookie` header is read
/// (HTTP/2 may split cookies over several); values that are not UTF-8 or
/// not shaped like such a token are skipped.
pub fn token_cookie<'a>(headers: &'a HeaderMap, name: &str, prefix: &str) -> Option<&'a str> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|cookies| cookies.split(';'))
        .filter_map(|cookie| cookie.trim().split_once('='))
        .find_map(|(cookie, value)| {
            (cookie == name && value.starts_with(prefix) && value.len() == token_len(prefix))
                .then_some(value)
        })
}

/// The session token of the first [`SESSION_COOKIE`] in `headers` that
/// holds one; `None` if there is none.
pub fn session_token(headers: &HeaderMap) -> Option<&str> {
    token_cookie(headers, SESSION_COOKIE, SESSION_PREFIX)
}

/// The browser binding of the first [`UPSTREAM_BINDING_COOKIE`] in
/// `headers` that holds one; `None` if there is none.
pub fn upstream_binding(headers: &HeaderMap) -> Option<&str> {
    token_cookie(headers, UPSTREAM_BINDING_COOKIE, UPSTREAM_BINDING_PREFIX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    const TOKEN: &str = "ses_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

    fn headers(cookies: &[&str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for cookie in cookies {
            headers.append(COOKIE, HeaderValue::from_str(cookie).unwrap());
        }
        headers
    }

    #[test]
    fn the_session_cookie_is_found_among_others() {
        let cookie = format!("theme=dark; {SESSION_COOKIE}={TOKEN}; lang=en");
        assert_eq!(session_token(&headers(&[&cookie])), Some(TOKEN));
    }

    #[test]
    fn every_cookie_header_is_read() {
        let cookie = format!("{SESSION_COOKIE}={TOKEN}");
        assert_eq!(
            session_token(&headers(&["theme=dark", &cookie])),
            Some(TOKEN)
        );
    }

    #[test]
    fn a_value_that_is_not_a_session_token_is_ignored() {
        let secret = format!("{SESSION_COOKIE}=svc_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
        assert_eq!(session_token(&headers(&[&secret])), None);
        let short = format!("{SESSION_COOKIE}=ses_short");
        assert_eq!(session_token(&headers(&[&short])), None);
        // The first well-formed one wins.
        let both = format!("{SESSION_COOKIE}=ses_short; {SESSION_COOKIE}={TOKEN}");
        assert_eq!(session_token(&headers(&[&both])), Some(TOKEN));
    }

    #[test]
    fn no_cookie_is_no_token() {
        assert_eq!(session_token(&headers(&[])), None);
        assert_eq!(session_token(&headers(&["airi_session=x"])), None);
    }

    #[test]
    fn the_binding_is_read_from_its_own_cookie() {
        let binding = "upb_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        let cookies = format!("{SESSION_COOKIE}={TOKEN}; {UPSTREAM_BINDING_COOKIE}={binding}");
        assert_eq!(upstream_binding(&headers(&[&cookies])), Some(binding));
        // A session token in the binding cookie is not a binding.
        let swapped = format!("{UPSTREAM_BINDING_COOKIE}={TOKEN}");
        assert_eq!(upstream_binding(&headers(&[&swapped])), None);
    }
}
