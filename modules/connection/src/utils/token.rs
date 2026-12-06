//! Opaque tokens: a client secret, an authorization request's ID, an
//! authorization code, an access token, a refresh token, a logout
//! request's ID, forward-auth's handshake state, code and grant, and the
//! IDs of a SAML sign-on request and of a SAML message waiting for the
//! browser.
//!
//! A token is its kind's prefix and 32 random bytes in unpadded base64url
//! (43 characters). Only the [`TokenHash`] of the whole string is stored.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// The prefix of an OIDC client secret.
pub const CLIENT_SECRET_PREFIX: &str = "cs_";
/// The prefix of an authorization request's ID.
pub const REQUEST_PREFIX: &str = "azr_";
/// The prefix of an authorization code.
pub const CODE_PREFIX: &str = "azc_";
/// The prefix of an access token.
pub const ACCESS_TOKEN_PREFIX: &str = "act_";
/// The prefix of a refresh token.
pub const REFRESH_TOKEN_PREFIX: &str = "rft_";
/// The prefix of a logout request's ID.
pub const LOGOUT_REQUEST_PREFIX: &str = "lgr_";
/// The prefix of a forward-auth handshake state.
pub const PROXY_STATE_PREFIX: &str = "fws_";
/// The prefix of a forward-auth handshake code.
pub const PROXY_CODE_PREFIX: &str = "fwc_";
/// The prefix of a forward-auth grant, the cookie of a protected host.
pub const PROXY_GRANT_PREFIX: &str = "fwd_";
/// The prefix of a SAML sign-on request's ID.
pub const SAML_REQUEST_PREFIX: &str = "smr_";
/// The prefix of the ID of a SAML message waiting for the browser.
pub const SAML_DELIVERY_PREFIX: &str = "smd_";

/// The longest text worth looking up as a token, in bytes; anything longer
/// is refused without hashing it.
pub const MAX_TOKEN_LEN: usize = 64;

/// The BLAKE3 hash of a token: what the database and the caches key it by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct TokenHash(pub [u8; 32]);

/// A fresh token of the kind `prefix` names.
pub fn generate(prefix: &str) -> String {
    let mut bytes = [0_u8; 32];
    rand::fill(&mut bytes);
    let mut token = String::with_capacity(prefix.len().saturating_add(43));
    token.push_str(prefix);
    URL_SAFE_NO_PAD.encode_string(bytes, &mut token);
    token
}

/// The hash `token` is stored under.
pub fn hash(token: &str) -> TokenHash {
    TokenHash(*blake3::hash(token.as_bytes()).as_bytes())
}

/// Whether `text` is shaped like a token of the kind `prefix` names: the
/// prefix and 43 base64url characters.
pub fn is_shaped(text: &str, prefix: &str) -> bool {
    text.strip_prefix(prefix).is_some_and(|rest| {
        rest.len() == 43
            && rest
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_fit_the_lookup_bound_and_differ() {
        let a = generate(CLIENT_SECRET_PREFIX);
        let b = generate(CLIENT_SECRET_PREFIX);
        assert!(a.starts_with(CLIENT_SECRET_PREFIX));
        assert_eq!(a.len(), CLIENT_SECRET_PREFIX.len() + 43);
        assert!(a.len() <= MAX_TOKEN_LEN);
        assert_ne!(a, b);
        assert_ne!(hash(&a), hash(&b));
    }

    #[test]
    fn only_a_token_of_the_kind_is_shaped_like_one() {
        let state = generate(PROXY_STATE_PREFIX);
        assert!(is_shaped(&state, PROXY_STATE_PREFIX));
        assert!(!is_shaped(&state, PROXY_CODE_PREFIX));
        assert!(!is_shaped(&state[..state.len() - 1], PROXY_STATE_PREFIX));
        let mut odd = state.clone();
        odd.replace_range(5..6, "/");
        assert!(!is_shaped(&odd, PROXY_STATE_PREFIX));
    }
}
