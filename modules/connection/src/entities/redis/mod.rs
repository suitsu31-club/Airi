//! Redis entities: the authorization requests and codes
//! ([`authorization`]), the logout requests ([`logout`]), the SAML sign-on
//! requests and the SAML messages waiting for the browser ([`saml`]), the
//! rendered OIDC documents ([`document`]), the signing key rotation lock
//! ([`signing_key`]) and forward-auth's codes, grants and decisions
//! ([`forward_auth`]). Keys a token names are written as the hex of its
//! [`TokenHash`].

pub mod authorization;
pub mod document;
pub mod forward_auth;
pub mod logout;
pub mod saml;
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
