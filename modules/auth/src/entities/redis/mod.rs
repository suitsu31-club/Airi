//! Redis entities: the caches of credentials checked on every request
//! ([`session`], [`secret`]), keyed by [`TokenHash`] and living 60 s each,
//! so a request reads PostgreSQL at most once a minute per credential; the
//! state of the sign-in flow ([`sign_in`]); passkey ceremonies waiting for
//! the authenticator ([`passkey`]); TOTP enrolments waiting for their
//! confirmation code ([`totp`]); mailed codes and links waiting to be
//! used ([`email_code`]); enrolment links for invited members
//! ([`enrolment_link`]); and authorizations waiting for an upstream
//! provider's callback ([`upstream`]).

pub mod email_code;
pub mod enrolment_link;
pub mod passkey;
pub mod secret;
pub mod session;
pub mod sign_in;
pub mod totp;
pub mod upstream;

use crate::utils::token::TokenHash;
use std::io::Write;
use uuid::Uuid;
use wakuwaku::entity::redis::Name;

impl Name for TokenHash {
    fn write_name(&self, key: &mut Vec<u8>) {
        for byte in self.0 {
            // Writing to a `Vec` never fails.
            let _ = write!(key, "{byte:02x}");
        }
    }
}

/// A session, by its ID: the key of what a member does in it over two
/// calls (a passkey registration, a TOTP enrolment).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionKey(pub Uuid);

impl Name for SessionKey {
    fn write_name(&self, key: &mut Vec<u8>) {
        // Writing to a `Vec` never fails.
        let _ = write!(key, "{}", self.0.hyphenated());
    }
}
