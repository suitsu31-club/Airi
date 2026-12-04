//! Invitation tokens: `inv_` and 32 random bytes in unpadded base64url
//! (47 characters), the shape of `auth`'s bearer tokens. Only the
//! [`TokenHash`] of the whole string is stored.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// The prefix of an invitation token.
pub const INVITATION_PREFIX: &str = "inv_";

/// The longest text worth looking up as a token, in bytes; anything longer
/// is refused without hashing it.
pub const MAX_TOKEN_LEN: usize = 64;

/// The BLAKE3 hash of a token: what `membership.invitation` keys it by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct TokenHash(pub [u8; 32]);

/// A fresh invitation token.
pub fn generate() -> String {
    let mut bytes = [0_u8; 32];
    rand::fill(&mut bytes);
    let mut token = String::with_capacity(INVITATION_PREFIX.len().saturating_add(43));
    token.push_str(INVITATION_PREFIX);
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
    fn tokens_fit_the_lookup_bound_and_differ() {
        let a = generate();
        let b = generate();
        assert!(a.starts_with(INVITATION_PREFIX));
        assert_eq!(a.len(), INVITATION_PREFIX.len() + 43);
        assert!(a.len() <= MAX_TOKEN_LEN);
        assert_ne!(a, b);
        assert_ne!(hash(&a), hash(&b));
    }
}
