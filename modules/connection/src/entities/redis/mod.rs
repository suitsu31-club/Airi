//! Redis entities: the authorization requests and codes
//! ([`authorization`]), the logout requests ([`logout`]), the rendered OIDC
//! documents ([`document`]) and the signing key rotation lock
//! ([`signing_key`]). Keys a token names are written as the hex of its
//! [`TokenHash`].

pub mod authorization;
pub mod document;
pub mod logout;
pub mod signing_key;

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
