//! Redis entities: the caches of credentials checked on every request, keyed
//! by [`TokenHash`]. Each entry lives 60 s, so a request reads PostgreSQL
//! at most once a minute per credential.

pub mod secret;
pub mod session;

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
