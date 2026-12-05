//! Email codes waiting to be used: one per sign-in flow, by the hash of the
//! flow's ID, and one per contact address being verified, by the address's
//! ID. Each emailed link points at its code. Asking again replaces the code,
//! and the older link then points at nothing; using either removes the code,
//! so a code and its link work once between them.
//!
//! Besides: the tries each code has taken, and the limits on asking for
//! codes, which take their sizes from `@auth/email_code`.

use super::sign_in::{AttemptKey, FLOW_LIFETIME, rate};
use crate::utils::token::TokenHash;
use kanau::{RkyvMessageDe, RkyvMessageSer};
use redis::RedisError;
use redis::aio::ConnectionLike;
use std::io::Write as _;
use std::time::Duration;
use uuid::Uuid;
use wakuwaku::entity::redis::collection::cache::Cache;
use wakuwaku::entity::redis::collection::token_bucket_limiter::TokenBucket;
use wakuwaku::entity::redis::{Name, RedisSource};
use wakuwaku::entity::{Entity, Execute, Query, Write};

/// A code mailed for a sign-in or step-up flow.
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
pub struct PendingSignInCode {
    /// Salts `code_hash`, keys the code's tries ([`CountTry`]), and
    /// identifies the notice.
    pub issue_id: Uuid,
    /// The member the flow had identified when the code was asked for;
    /// `None`: nobody, and nothing was mailed.
    pub member_id: Option<Uuid>,
    /// [`email_code::hash`](crate::utils::email_code::hash) of the code;
    /// `None` when the flow's step didn't offer `email_code`.
    pub code_hash: Option<[u8; 32]>,
    /// The [`TokenHash`] of the link's token; `None` when the flow's step
    /// didn't offer `magic_link`.
    pub link_hash: Option<[u8; 32]>,
    /// The flow is a step-up, which never moves to another browser.
    pub step_up: bool,
}

/// How long a sign-in code works: no longer than a flow lives.
pub const SIGN_IN_CODE_LIFETIME: Duration = FLOW_LIFETIME;

/// Each flow's code, by the hash of the flow's ID.
pub const SIGN_IN_CODES: Cache<TokenHash, PendingSignInCode> =
    Cache::new("auth_email_code_sign_in", SIGN_IN_CODE_LIFETIME);

/// What a sign-in link opens: the flow whose code it was mailed with.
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
pub struct SignInLink {
    /// The [`TokenHash`] of the flow's ID.
    pub flow_hash: [u8; 32],
}

/// Each sign-in link, by the hash of its token.
pub const SIGN_IN_LINKS: Cache<TokenHash, SignInLink> =
    Cache::new("auth_email_code_sign_in_link", SIGN_IN_CODE_LIFETIME);

/// A code mailed to verify a contact address.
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
pub struct PendingContactCode {
    /// Salts `code_hash`, keys the code's tries, and identifies the notice.
    pub issue_id: Uuid,
    /// The member whose address it is.
    pub member_id: Uuid,
    pub code_hash: [u8; 32],
    /// The [`TokenHash`] of the link's token.
    pub link_hash: [u8; 32],
}

/// A contact address, by its ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContactKey(pub Uuid);

impl Name for ContactKey {
    fn write_name(&self, key: &mut Vec<u8>) {
        // Writing to a `Vec` never fails.
        let _ = write!(key, "{}", self.0.hyphenated());
    }
}

/// How long a contact-address code works.
pub const CONTACT_CODE_LIFETIME: Duration = Duration::from_secs(3_600);

/// Each address's code, by the address.
pub const CONTACT_CODES: Cache<ContactKey, PendingContactCode> =
    Cache::new("auth_email_code_contact", CONTACT_CODE_LIFETIME);

/// What a verification link opens: the address whose code it was mailed
/// with.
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
pub struct ContactLink {
    pub address_id: Uuid,
}

/// Each verification link, by the hash of its token.
pub const CONTACT_LINKS: Cache<TokenHash, ContactLink> =
    Cache::new("auth_email_code_contact_link", CONTACT_CODE_LIFETIME);

/// The codes left to each identifier: `max_requests`, regained evenly over
/// `window_secs`. A contact address counts as the identifier of its text
/// ([`identifier_hash`](super::sign_in::identifier_hash)), so a sign-in
/// typing an address and a verification of it share one bucket.
pub fn request_bucket(max_requests: u32, window_secs: u64) -> TokenBucket<AttemptKey> {
    let (capacity, rate) = rate(max_requests, window_secs);
    TokenBucket::new("auth_email_code_requests", capacity, rate)
}

/// The codes left to each client address, by
/// [`address_name`](base::entities::redis::address_name).
pub fn address_bucket(max_requests: u32, window_secs: u64) -> TokenBucket<str> {
    let (capacity, rate) = rate(max_requests, window_secs);
    TokenBucket::new("auth_email_code_address", capacity, rate)
}

/// The tries a code has taken: a counter per issue that expires with it.
#[derive(Debug, Clone, Copy)]
pub struct Tries;

impl Entity for Tries {}

/// Count one more try of the code of `issue`, which lives `ttl`. Outputs
/// the tries so far, this one included: counted before the code is
/// compared, so concurrent tries never exceed the limit.
#[derive(Debug, Clone, Copy)]
pub struct CountTry {
    pub issue: Uuid,
    pub ttl: Duration,
}

impl Query for CountTry {
    type Effect = Write<Tries>;
}

impl<C> Execute<RedisSource<C>> for CountTry
where
    C: ConnectionLike + Clone + Send + Sync,
{
    type Output = u64;
    type Error = RedisError;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut C) -> Result<u64, RedisError> {
        let key = format!("auth_email_code_tries:{}", self.issue.hyphenated());
        let ttl_ms = u64::try_from(self.ttl.as_millis())
            .unwrap_or(u64::MAX)
            .max(1);
        // The counter starts at 0 with the code's lifetime; INCR keeps it.
        let (tries,): (u64,) = redis::pipe()
            .atomic()
            .cmd("SET")
            .arg(&key)
            .arg(0)
            .arg("NX")
            .arg("PX")
            .arg(ttl_ms)
            .ignore()
            .cmd("INCR")
            .arg(&key)
            .query_async(conn)
            .await?;
        Ok(tries)
    }
}
