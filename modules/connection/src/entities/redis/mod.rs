//! Redis entities, keyed by [`TokenHash`] where a token names them.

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
