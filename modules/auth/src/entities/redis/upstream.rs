//! Authorizations at upstream providers waiting for the provider to send
//! the browser back, by the hash of their `state`. One works once: the
//! callback removes it.

use crate::utils::token::TokenHash;
use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::time::Duration;
use uuid::Uuid;
use wakuwaku::entity::redis::collection::cache::Cache;

/// An authorization request sent to a provider, and what finishing it
/// needs.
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
pub struct PendingAuthorization {
    pub provider_id: Uuid,
    /// The BLAKE3 hash of the browser binding: the cookie only the browser
    /// that began the authorization holds.
    pub binding: [u8; 32],
    /// The PKCE `code_verifier`.
    pub code_verifier: String,
    /// The OpenID `nonce` its ID token must carry; `None` for a provider
    /// without OpenID Connect.
    pub nonce: Option<String>,
    /// Where the code is exchanged and the profile read, as the provider
    /// said when the authorization began.
    pub endpoints: PendingEndpoints,
    /// The redirection URI the request named; the code exchange names it
    /// again.
    pub redirect_uri: String,
    /// A path on the web origin to send the browser back to.
    pub return_to: String,
    pub purpose: UpstreamPurpose,
}

/// The endpoints of a provider an authorization finishes at.
#[derive(Debug, Clone, PartialEq, Eq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct PendingEndpoints {
    pub token: String,
    /// The OpenID UserInfo endpoint, if the provider has one.
    pub userinfo: Option<String>,
    /// The OpenID issuer; `None` for a provider without OpenID Connect.
    pub issuer: Option<String>,
    /// Send the client credentials with HTTP Basic authentication rather
    /// than in the request body.
    pub basic_auth: bool,
}

/// What an authorization is for.
#[derive(Debug, Clone, PartialEq, Eq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub enum UpstreamPurpose {
    /// A factor of the sign-in flow whose ID hashes to `flow`, begun from
    /// the client address `ip`. With `enrolment`, a first sign-in links the
    /// account to that invited member and activates it.
    SignIn {
        flow: [u8; 32],
        ip: String,
        enrolment: Option<PendingEnrolment>,
    },
    /// Link the account to `member`, signed in already.
    Link { member: Uuid },
}

/// An invited member enrolling the account as its first credential, with
/// the names it picked.
#[derive(Debug, Clone, PartialEq, Eq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct PendingEnrolment {
    pub member: Uuid,
    pub username: Option<String>,
    pub display_name: Option<String>,
}

/// How long the visitor has at the provider.
pub const AUTHORIZATION_LIFETIME: Duration = Duration::from_secs(600);

/// Each authorization in progress, by the hash of its `state`.
pub const AUTHORIZATIONS: Cache<TokenHash, PendingAuthorization> =
    Cache::new("auth_upstream_authorization", AUTHORIZATION_LIFETIME);
