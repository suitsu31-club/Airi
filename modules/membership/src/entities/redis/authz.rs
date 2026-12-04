//! The permission caches: each subject's effective permissions, and each
//! group's ancestors. Both are dropped by the transaction hook after every
//! write that can change them
//! ([`InvalidateAuthz`](crate::services::authz_cache::InvalidateAuthz)).

use crate::entities::db::group::GroupId;
use crate::entities::db::subject::SubjectId;
use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::io::Write;
use std::time::Duration;
use uuid::Uuid;
use wakuwaku::entity::redis::Name;
use wakuwaku::entity::redis::collection::cache::Cache;
use wakuwaku::entity::redis::collection::lock::Lock;

impl Name for SubjectId {
    fn write_name(&self, key: &mut Vec<u8>) {
        // Writing to a `Vec` never fails.
        let _ = write!(key, "{}", self.0.hyphenated());
    }
}

impl Name for GroupId {
    fn write_name(&self, key: &mut Vec<u8>) {
        // Writing to a `Vec` never fails.
        let _ = write!(key, "{}", self.0.hyphenated());
    }
}

/// The group permissions a subject holds through its group-role grants in
/// one group: they cover `anchor` and every group under it.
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
pub struct GroupPermissions {
    pub anchor: Uuid,
    /// Sorted, without duplicates.
    pub permissions: Vec<String>,
}

/// What a subject may do, as of the moment it was loaded.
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
pub struct SubjectAuthz {
    /// Whether the subject exists, has the expected kind, and is active. An
    /// inactive subject is denied every check.
    pub active: bool,
    /// Holds root: allowed every check.
    pub root: bool,
    /// Holds secret: allowed every read check.
    pub secret: bool,
    /// Organization permission names, sorted, without duplicates.
    pub organization: Vec<String>,
    /// Group permissions, one entry per anchor group.
    pub group: Vec<GroupPermissions>,
    /// Unix milliseconds at which a validity window opens or closes and this
    /// value goes stale; `None` if no window will.
    pub stale_at_unix_ms: Option<i64>,
}

/// A group's ancestors: the group itself first, then each parent up to its
/// top-level group.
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
pub struct GroupAncestors(pub Vec<Uuid>);

/// Each subject's [`SubjectAuthz`].
pub const SUBJECT_AUTHZ: Cache<SubjectId, SubjectAuthz> =
    Cache::new("membership_authz", Duration::from_secs(300));

/// Each group's [`GroupAncestors`].
pub const GROUP_ANCESTORS: Cache<GroupId, GroupAncestors> =
    Cache::new("membership_group_ancestors", Duration::from_secs(300));

/// Keeps each validity-window job to one replica at a time: the expiry job
/// (`"expiry"`) and the expiry-notice job (`"expiry_notice"`).
pub const EXPIRY_LOCK: Lock<str> = Lock::new("membership_expiry", Duration::from_secs(120));
