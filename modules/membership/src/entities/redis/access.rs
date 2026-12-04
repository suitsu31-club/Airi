//! The access caches: each resource's rule, and what each member's access
//! depends on. Both are dropped by the transaction hook after every write
//! that can change them
//! ([`InvalidateAuthz`](crate::services::authz_cache::InvalidateAuthz)).
//!
//! A cached rule may still name a group or role deleted since: no member's
//! [`SubjectAccess`] names it any more (the deletion drops theirs), so it
//! admits nobody.

use crate::entities::db::access_rule::ResourceKey;
use crate::entities::db::subject::SubjectId;
use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::io::Write;
use std::time::Duration;
use uuid::Uuid;
use wakuwaku::entity::redis::Name;
use wakuwaku::entity::redis::collection::cache::Cache;

impl Name for ResourceKey {
    fn write_name(&self, key: &mut Vec<u8>) {
        // Writing to a `Vec` never fails. The ID has a fixed length, so the
        // key is unambiguous whatever the kind holds.
        let _ = write!(key, "{}/{}", self.kind, self.id.hyphenated());
    }
}

/// A resource's rule, as of the moment it was loaded.
#[derive(
    Debug,
    Clone,
    Default,
    PartialEq,
    Eq,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    RkyvMessageSer,
    RkyvMessageDe,
)]
pub struct CachedAccessRule {
    /// The owner's subject ID; `None` without an owner.
    pub owner: Option<Uuid>,
    /// Every active member is admitted.
    pub everyone: bool,
    /// Group IDs, sorted.
    pub groups: Vec<Uuid>,
    /// Role IDs, sorted.
    pub roles: Vec<Uuid>,
}

/// What a subject's access depends on, as of the moment it was loaded.
#[derive(
    Debug,
    Clone,
    Default,
    PartialEq,
    Eq,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    RkyvMessageSer,
    RkyvMessageDe,
)]
pub struct SubjectAccess {
    /// Whether the subject exists, has the expected kind, and is active. An
    /// inactive subject is admitted nowhere.
    pub active: bool,
    /// The groups it counts as a member of, sorted.
    pub groups: Vec<Uuid>,
    /// The roles it holds, sorted.
    pub roles: Vec<Uuid>,
    /// Unix milliseconds at which a validity window opens or closes and this
    /// value goes stale; `None` if no window will.
    pub stale_at_unix_ms: Option<i64>,
}

/// Each resource's [`CachedAccessRule`]. A resource without a rule isn't
/// cached.
pub const ACCESS_RULES: Cache<ResourceKey, CachedAccessRule> =
    Cache::new("membership_access_rule", Duration::from_secs(300));

/// Each subject's [`SubjectAccess`].
pub const SUBJECT_ACCESS: Cache<SubjectId, SubjectAccess> =
    Cache::new("membership_access", Duration::from_secs(300));
