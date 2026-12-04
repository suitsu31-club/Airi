//! The session cookie: how a browser carries its session to the public
//! HTTP endpoints (`connection`'s `/authorize`, forward-auth).
//!
//! `auth` owns its name and format. The cookie is [`SESSION_COOKIE`]; its
//! value is the session token itself (`ses_` and 43 base64url characters);
//! its attributes are `HttpOnly; Secure; SameSite=Lax; Path=/`, without
//! `Domain`, as the `__Host-` prefix requires. The web server sets it when a
//! sign-in completes; Rust only reads it, with [`session_token`].

use crate::utils::token::SESSION_PREFIX;
use axum::http::HeaderMap;
use axum::http::header::COOKIE;

/// The name of the session cookie.
pub const SESSION_COOKIE: &str = "__Host-airi_session";

/// The length of a session token: its prefix and 43 base64url characters.
const SESSION_TOKEN_LEN: usize = SESSION_PREFIX.len() + 43;

/// The session token of the first [`SESSION_COOKIE`] in `headers` that
/// holds one; `None` if there is none. Every `Cookie` header is read
/// (HTTP/2 may split cookies over several); values that are not UTF-8 or
/// not shaped like a session token are skipped.
pub fn session_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|cookies| cookies.split(';'))
        .filter_map(|cookie| cookie.trim().split_once('='))
        .find_map(|(name, value)| {
            (name == SESSION_COOKIE
                && value.starts_with(SESSION_PREFIX)
                && value.len() == SESSION_TOKEN_LEN)
                .then_some(value)
        })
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
}
