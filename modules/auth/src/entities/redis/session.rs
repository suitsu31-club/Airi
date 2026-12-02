//! The session cache: what resolving a session token needs, without reading
//! `auth.session`.

use crate::utils::token::TokenHash;
use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::time::Duration;
use uuid::Uuid;
use wakuwaku::entity::redis::collection::cache::Cache;

/// A live session, as of the moment it was cached.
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
pub struct CachedSession {
    pub session_id: Uuid,
    pub member_id: Uuid,
    pub authenticated_at_unix_ms: i64,
    pub expires_at_unix_ms: i64,
    /// [`method::name`](crate::utils::method::name)s.
    pub methods: Vec<String>,
}

/// Each live session by the hash of its token. Revoking a session removes
/// its entry.
pub const SESSION_CACHE: Cache<TokenHash, CachedSession> =
    Cache::new("auth_session", Duration::from_secs(60));
