//! The rendered OIDC documents (JWKS, discovery), cached for 60 s so the
//! public endpoints don't read PostgreSQL on every request. A change of the
//! keys removes the JWKS entry.

use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::time::Duration;
use wakuwaku::entity::redis::collection::cache::Cache;

/// A document as the JSON text the endpoint serves.
#[derive(
    Debug, Clone, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize, RkyvMessageSer, RkyvMessageDe,
)]
pub struct CachedDocument {
    pub json: String,
}

/// Named by [`JWKS_DOCUMENT`] or [`DISCOVERY_DOCUMENT`].
pub const DOCUMENTS: Cache<str, CachedDocument> =
    Cache::new("connection_oidc_document", Duration::from_secs(60));

/// The JWKS document's name in [`DOCUMENTS`].
pub const JWKS_DOCUMENT: &str = "jwks";
/// The discovery document's name in [`DOCUMENTS`].
pub const DISCOVERY_DOCUMENT: &str = "discovery";
