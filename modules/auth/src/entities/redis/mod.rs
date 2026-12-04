//! Redis entities: the caches of credentials checked on every request
//! ([`session`], [`secret`]), keyed by [`TokenHash`] and living 60 s each,
//! so a request reads PostgreSQL at most once a minute per credential; the
//! state of the sign-in flow ([`sign_in`]); and passkey ceremonies waiting
//! for the authenticator ([`passkey`]).

pub mod passkey;
pub mod secret;
pub mod session;
pub mod sign_in;

use crate::utils::token::TokenHash;
use std::io::Write;
use wakuwaku::entity::redis::Name;

impl Name for TokenHash {
    fn write_name(&self, key: &mut Vec<u8>) {
        for byte in self.0 {
            // Writing to a `Vec` never fails.
            let _ = write!(key, "{byte:02x}");
        }
    }
}
