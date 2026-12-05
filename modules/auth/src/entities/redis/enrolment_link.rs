//! Enrolment links an administrator issued to invited members, by the hash
//! of the link's token. Opening one removes it, so a link works once.

use crate::utils::token::TokenHash;
use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::time::Duration;
use wakuwaku::entity::redis::collection::cache::Cache;

/// What an enrolment link opens: the invited member's enrolment.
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
pub struct EnrolmentLink {
    pub member_id: uuid::Uuid,
}

/// How long an enrolment link works: 7 days, the web frontend's default
/// invitation lifetime.
pub const ENROLMENT_LINK_LIFETIME: Duration = Duration::from_secs(604_800);

/// Each enrolment link, by the hash of its token.
pub const ENROLMENT_LINKS: Cache<TokenHash, EnrolmentLink> =
    Cache::new("auth_enrolment_link", ENROLMENT_LINK_LIFETIME);
