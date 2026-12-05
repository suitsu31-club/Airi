//! The sign-in flow in Redis: the flows in progress, the attempt limits,
//! the identifiers locked out, and the throttle of lockout notices.
//!
//! The limits and the lockout take their sizes from `@auth/fail_to_ban`, so
//! their collections are built per call instead of declared as constants.

use crate::utils::token::TokenHash;
use kanau::{RkyvMessageDe, RkyvMessageSer};
use redis::RedisError;
use redis::aio::ConnectionLike;
use std::io::Write as _;
use std::time::Duration;
use uuid::Uuid;
use wakuwaku::entity::redis::collection::cache::Cache;
use wakuwaku::entity::redis::collection::lock::Lock;
use wakuwaku::entity::redis::collection::token_bucket_limiter::{Rate, TokenBucket};
use wakuwaku::entity::redis::{Name, RedisSource};
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// A sign-in or step-up in progress.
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
pub struct FlowState {
    /// Names the flow in audit records. Unlike the flow's ID it is no
    /// secret, and it stays when a mailed link moves the flow to another
    /// browser.
    pub id: Uuid,
    /// [`identifier_hash`] of what the visitor typed; `None` when
    /// the flow began without an identifier.
    pub identifier_hash: Option<[u8; 32]>,
    /// The member signing in: the active member the identifier names, or
    /// the one a method identified. `None` while nobody is identified, and
    /// for an identifier that names no active member.
    pub member_id: Option<Uuid>,
    /// [`method::name`](crate::utils::method::name)s of the methods that
    /// verified their credential, in order.
    pub satisfied: Vec<String>,
    /// A path on the web origin to return to.
    pub return_to: Option<String>,
    /// The session a step-up re-authenticates; `None` for a sign-in.
    pub step_up_session: Option<Uuid>,
    /// The invited member this flow enrols a first credential for; `None`
    /// for a sign-in or step-up.
    pub enrolment: Option<PendingEnrolment>,
}

/// An invited member enrolling its first credential, with the names its
/// invitation set and the ones it picked.
#[derive(Debug, Clone, PartialEq, Eq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct PendingEnrolment {
    pub member: Uuid,
    /// The username the invitation fixed; the visitor can't change it.
    pub fixed_username: Option<String>,
    /// The display name the invitation set.
    pub invitation_display_name: Option<String>,
    /// The username the visitor picked.
    pub username: Option<String>,
    /// The display name the visitor picked.
    pub display_name: Option<String>,
}

impl PendingEnrolment {
    /// The username the member gets: the one picked, else the fixed one.
    pub fn username(&self) -> Option<&str> {
        self.username.as_deref().or(self.fixed_username.as_deref())
    }

    /// The display name the member gets, when known: the one picked, else
    /// the invitation's.
    pub fn display_name(&self) -> Option<&str> {
        self.display_name
            .as_deref()
            .or(self.invitation_display_name.as_deref())
    }
}

/// How long a flow lives after it began or last gained a factor.
pub const FLOW_LIFETIME: Duration = Duration::from_secs(600);

/// Each flow by the hash of its ID. Completing a flow removes it.
pub const FLOWS: Cache<TokenHash, FlowState> = Cache::new("auth_sign_in_flow", FLOW_LIFETIME);

/// What failed attempts are counted against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttemptKey {
    /// The [`identifier_hash`] of a typed identifier. Used whether or not
    /// it names a member, so both lock alike.
    Identifier([u8; 32]),
    /// A member identified without a typed identifier.
    Member(Uuid),
}

/// The BLAKE3 hash of an identifier a visitor typed, without its case.
pub fn identifier_hash(identifier: &str) -> [u8; 32] {
    *blake3::hash(identifier.to_lowercase().as_bytes()).as_bytes()
}

impl Name for AttemptKey {
    fn write_name(&self, key: &mut Vec<u8>) {
        // Writing to a `Vec` never fails.
        match self {
            Self::Identifier(hash) => {
                key.extend_from_slice(b"i:");
                for byte in hash {
                    let _ = write!(key, "{byte:02x}");
                }
            }
            Self::Member(id) => {
                let _ = write!(key, "m:{}", id.hyphenated());
            }
        }
    }
}

/// `count` tokens regained evenly over `secs` seconds; a `0` counts as `1`.
pub(super) fn rate(count: u32, secs: u64) -> (u64, Rate) {
    let count = u64::from(count.max(1));
    (count, Rate::new(count, Duration::from_secs(secs.max(1))))
}

/// The failures left to each [`AttemptKey`]: `max_failures`, regained
/// evenly over `find_time_secs`.
pub fn failure_bucket(max_failures: u32, find_time_secs: u64) -> TokenBucket<AttemptKey> {
    let (capacity, rate) = rate(max_failures, find_time_secs);
    TokenBucket::new("auth_sign_in_failures", capacity, rate)
}

/// The attempts left to each client address, by
/// [`address_name`](base::entities::redis::address_name): `max_attempts`,
/// regained evenly over `find_time_secs`.
pub fn address_bucket(max_attempts: u32, find_time_secs: u64) -> TokenBucket<str> {
    let (capacity, rate) = rate(max_attempts, find_time_secs);
    TokenBucket::new("auth_sign_in_address", capacity, rate)
}

/// The member a lockout notice goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoticeKey(pub Uuid);

impl Name for NoticeKey {
    fn write_name(&self, key: &mut Vec<u8>) {
        // Writing to a `Vec` never fails.
        let _ = write!(key, "{}", self.0.hyphenated());
    }
}

/// Held by a member for `interval_secs` after a lockout notice: whoever
/// takes it may send the next one.
pub fn notice_throttle(interval_secs: u64) -> Lock<NoticeKey> {
    Lock::new(
        "auth_sign_in_lockout_notice",
        Duration::from_secs(interval_secs),
    )
}

/// An identifier refused every attempt: a key that expires with the
/// lockout and holds its end in Unix milliseconds.
#[derive(Debug, Clone, Copy)]
pub struct Lockout;

impl Entity for Lockout {}

fn lockout_key(key: &AttemptKey) -> Vec<u8> {
    let mut name = b"auth_sign_in_lockout:".to_vec();
    key.write_name(&mut name);
    name
}

/// Lock `key` until `until_unix_ms`, `ttl` from now, unless it is locked
/// already. Outputs whether this call locked it, so concurrent failures
/// announce one lockout.
#[derive(Debug, Clone, Copy)]
pub struct SetLockout {
    pub key: AttemptKey,
    pub until_unix_ms: i64,
    pub ttl: Duration,
}

impl Query for SetLockout {
    type Effect = Write<Lockout>;
}

impl<C> Execute<RedisSource<C>> for SetLockout
where
    C: ConnectionLike + Clone + Send + Sync,
{
    type Output = bool;
    type Error = RedisError;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut C) -> Result<bool, RedisError> {
        let ttl_ms = u64::try_from(self.ttl.as_millis())
            .unwrap_or(u64::MAX)
            .max(1);
        redis::cmd("SET")
            .arg(lockout_key(&self.key))
            .arg(self.until_unix_ms)
            .arg("NX")
            .arg("PX")
            .arg(ttl_ms)
            .query_async(conn)
            .await
    }
}

/// When the lockout of `key` ends, in Unix milliseconds; `None` if it
/// isn't locked.
#[derive(Debug, Clone, Copy)]
pub struct FindLockout {
    pub key: AttemptKey,
}

impl Query for FindLockout {
    type Effect = Read<Lockout>;
}

impl<C> Execute<RedisSource<C>> for FindLockout
where
    C: ConnectionLike + Clone + Send + Sync,
{
    type Output = Option<i64>;
    type Error = RedisError;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut C) -> Result<Option<i64>, RedisError> {
        redis::cmd("GET")
            .arg(lockout_key(&self.key))
            .query_async(conn)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(key: &impl Name) -> String {
        let mut bytes = Vec::new();
        key.write_name(&mut bytes);
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn an_identifier_is_counted_without_case_and_apart_from_members() {
        assert_eq!(identifier_hash("Ann"), identifier_hash("ann"));
        assert_ne!(identifier_hash("ann"), identifier_hash("bob"));

        let id = Uuid::from_u128(7);
        assert_eq!(name(&AttemptKey::Member(id)), format!("m:{id}"));
        let typed = name(&AttemptKey::Identifier(identifier_hash("ann")));
        assert!(typed.starts_with("i:") && typed.len() == 66, "{typed}");
    }
}
