//! Bearer tokens: a session token, a service-account secret, the ID of a
//! sign-in flow, the token of an emailed link, the token of an enrolment
//! link, or the `state` of an upstream authorization and the cookie binding
//! it to its browser.
//!
//! A token is its kind's prefix and 32 random bytes in unpadded base64url
//! (43 characters). Only the [`TokenHash`] of the whole string is stored.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// The prefix of a session token.
pub const SESSION_PREFIX: &str = "ses_";
/// The prefix of a service-account secret.
pub const SERVICE_SECRET_PREFIX: &str = "svc_";
/// The prefix of a sign-in flow's ID.
pub const FLOW_PREFIX: &str = "flw_";
/// The prefix of the token an emailed link holds.
pub const MAGIC_LINK_PREFIX: &str = "mln_";
/// The prefix of the token an enrolment link holds.
pub const ENROLMENT_LINK_PREFIX: &str = "enl_";
/// The prefix of the `state` an upstream authorization request carries.
pub const UPSTREAM_STATE_PREFIX: &str = "ust_";
/// The prefix of the browser binding of an upstream authorization.
pub const UPSTREAM_BINDING_PREFIX: &str = "upb_";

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_carry_their_prefix_and_differ() {
        let a = generate(SESSION_PREFIX);
        let b = generate(SESSION_PREFIX);
        assert!(a.starts_with(SESSION_PREFIX));
        assert_eq!(a.len(), SESSION_PREFIX.len() + 43);
        assert_ne!(a, b);
        assert_ne!(hash(&a), hash(&b));
    }
}
