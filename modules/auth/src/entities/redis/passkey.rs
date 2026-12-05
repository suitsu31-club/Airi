//! Passkey ceremonies waiting for the authenticator's answer: a
//! registration under the session that began it or, for an enrolment, its
//! flow; a sign-in under its flow.
//! A ceremony is single use: finishing it removes it, and beginning another
//! replaces it.

use super::SessionKey;
use crate::utils::token::TokenHash;
use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::time::Duration;
use wakuwaku::entity::redis::collection::cache::Cache;

/// The challenge of a ceremony, and what checking the answer needs.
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
pub struct PendingCeremony {
    /// The webauthn-rs state as JSON: a `PasskeyRegistration` or a
    /// `DiscoverableAuthentication`.
    pub state: String,
}

/// How long the browser lets the member answer a ceremony.
pub const AUTHENTICATOR_TIMEOUT: Duration = Duration::from_secs(300);

/// How long a ceremony waits: [`AUTHENTICATOR_TIMEOUT`] and a minute for the
/// answer to reach app-server.
pub const CEREMONY_LIFETIME: Duration = Duration::from_secs(360);

/// Each registration in progress, by its session.
pub const REGISTRATIONS: Cache<SessionKey, PendingCeremony> =
    Cache::new("auth_passkey_registration", CEREMONY_LIFETIME);

/// Each passkey sign-in in progress, by the hash of its flow's ID.
pub const ASSERTIONS: Cache<TokenHash, PendingCeremony> =
    Cache::new("auth_passkey_sign_in", CEREMONY_LIFETIME);

/// Each passkey enrolment in progress, by the hash of its flow's ID.
pub const ENROLMENTS: Cache<TokenHash, PendingCeremony> =
    Cache::new("auth_passkey_enrolment", CEREMONY_LIFETIME);
