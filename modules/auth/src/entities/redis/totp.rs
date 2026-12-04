//! TOTP enrolments waiting for their confirmation code, under the session
//! that began them. Confirming one removes it; beginning another replaces
//! it.

use super::SessionKey;
use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::time::Duration;
use wakuwaku::entity::redis::collection::cache::Cache;

/// The secret an enrolment shows the member, until the member proves its
/// app holds it.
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
pub struct PendingTotp {
    pub secret: Vec<u8>,
}

/// How long an enrolment waits for its confirmation code.
pub const ENROLMENT_LIFETIME: Duration = Duration::from_secs(600);

/// Each enrolment in progress, by its session.
pub const ENROLMENTS: Cache<SessionKey, PendingTotp> =
    Cache::new("auth_totp_enrolment", ENROLMENT_LIFETIME);
