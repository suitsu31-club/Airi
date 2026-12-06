//! The rendered public documents (the OIDC JWKS and discovery documents,
//! the SAML IdP metadata), cached for 60 s so the public endpoints don't
//! read PostgreSQL on every request. A change of the keys or certificates
//! removes their entry.

use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::time::Duration;
use wakuwaku::entity::redis::collection::cache::Cache;

/// A document as the text the endpoint serves.
#[derive(
    Debug, Clone, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize, RkyvMessageSer, RkyvMessageDe,
)]
pub struct CachedDocument {
    /// The text the endpoint serves.
    pub body: String,
}

/// Named by [`JWKS_DOCUMENT`], [`DISCOVERY_DOCUMENT`] or
/// [`SAML_METADATA_DOCUMENT`].
pub const DOCUMENTS: Cache<str, CachedDocument> =
    Cache::new("connection_oidc_document", Duration::from_secs(60));

/// The JWKS document's name in [`DOCUMENTS`].
pub const JWKS_DOCUMENT: &str = "jwks";
/// The discovery document's name in [`DOCUMENTS`].
pub const DISCOVERY_DOCUMENT: &str = "discovery";
/// The SAML IdP metadata's name in [`DOCUMENTS`].
pub const SAML_METADATA_DOCUMENT: &str = "saml_metadata";
