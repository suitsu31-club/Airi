//! The service-account secret cache: what verifying a secret needs, without
//! reading `auth.service_account_secret`.

use crate::utils::token::TokenHash;
use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::time::Duration;
use uuid::Uuid;
use wakuwaku::entity::redis::collection::cache::Cache;

/// A valid secret, as of the moment it was cached.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    RkyvMessageSer,
    RkyvMessageDe,
)]
pub struct CachedSecret {
    pub secret_id: Uuid,
    pub service_account_id: Uuid,
    /// `None`: never expires.
    pub expires_at_unix_ms: Option<i64>,
}

/// Each valid secret by its hash. Revoking or rotating a secret removes its
/// entry.
pub const SECRET_CACHE: Cache<TokenHash, CachedSecret> =
    Cache::new("auth_service_secret", Duration::from_secs(60));
