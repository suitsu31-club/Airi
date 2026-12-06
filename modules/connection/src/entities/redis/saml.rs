//! SAML's state in Redis: the sign-on requests waiting for the member to
//! sign in or to be admitted ([`SAML_REQUESTS`]), and the finished messages
//! waiting for the browser to carry them to the service provider
//! ([`SAML_DELIVERIES`]).

use crate::utils::token::TokenHash;
use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::time::Duration;
use uuid::Uuid;
use wakuwaku::entity::redis::collection::cache::Cache;

/// A SAML request exactly as the browser sent it. It is read again after
/// the member acted, because a parsed request can't be stored.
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
pub enum SamlInput {
    /// HTTP-Redirect: the raw query string, still percent-encoded (a
    /// detached signature covers its bytes).
    Redirect { query: String },
    /// HTTP-POST: the decoded form fields.
    Post { fields: Vec<(String, String)> },
}

/// A sign-on request, between `/saml/sso` and the response.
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
pub struct SamlRequestState {
    pub application_id: Uuid,
    pub input: SamlInput,
    /// When `/saml/sso` accepted it, in Unix milliseconds.
    pub created_at_unix_ms: i64,
}

/// Each sign-on request by the hash of its ID (`smr_…`); it lives 10
/// minutes from when it was last written. Answering removes it.
pub const SAML_REQUESTS: Cache<TokenHash, SamlRequestState> =
    Cache::new("connection_saml_request", Duration::from_secs(600));

/// How a finished message reaches the service provider.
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
pub enum SamlDelivery {
    /// HTTP-Redirect: the browser goes to `location`.
    Redirect { location: String },
    /// HTTP-POST: the browser posts `fields` to `action`.
    Post {
        action: String,
        fields: Vec<(String, String)>,
    },
}

/// Each message waiting for the browser, by the hash of its ID (`smd_…`).
/// It lives 11 minutes, so it outlives the logout request (10 minutes) that
/// points at it. Reading removes it.
pub const SAML_DELIVERIES: Cache<TokenHash, SamlDelivery> =
    Cache::new("connection_saml_delivery", Duration::from_secs(660));
