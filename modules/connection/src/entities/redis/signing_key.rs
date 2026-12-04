//! The lock that lets one replica at a time rotate the signing keys.

use std::time::Duration;
use wakuwaku::entity::redis::collection::lock::Lock;

/// Held by the rotation job under [`ROTATION_LOCK_NAME`]; it expires after
/// 120 s if a replica dies holding it.
pub const SIGNING_KEY_LOCK: Lock<str> =
    Lock::new("connection_signing_key", Duration::from_secs(120));

/// The rotation job's name in [`SIGNING_KEY_LOCK`].
pub const ROTATION_LOCK_NAME: &str = "rotation";
