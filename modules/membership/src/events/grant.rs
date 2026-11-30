//! Topic `membership_grant`: role grants, of both kinds.
//!
//! Every event is **public**, published by `membership` (`RoleService`,
//! `GroupService` for grants removed with their membership, and the expiry
//! job), and has no consumer yet.

use super::{EventSubject, RemovalReason, event};
use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::hash::DefaultHasher;
use uuid::Uuid;
use wakuwaku::iggy::{IggySuperPartitionName, PartitionKey};

/// Routes events of one grant (by its ID) to `membership_grant`.
/// `DefaultHasher` is stable while every publisher uses the pinned toolchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GrantKey(pub Uuid);

impl PartitionKey for GrantKey {
    type PartitionMerge = DefaultHasher;
    const SUPER_PARTITION_NAME: IggySuperPartitionName = IggySuperPartitionName("membership_grant");
}

/// Who holds a grant.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    RkyvMessageSer,
    RkyvMessageDe,
)]
pub enum GrantHolder {
    /// An organization role held by a subject.
    Subject(EventSubject),
    /// An organization role held by a group (its ID).
    Group(Uuid),
    /// A group role held by a direct member of the group.
    GroupSubject { group: Uuid, subject: EventSubject },
}

/// **Public event**: a role was granted.
///
/// Published by: `membership` (`GrantOrganizationRole`, `GrantGroupRole`)
/// Consumed by: none yet
/// Route: topic `membership_grant`, type tag `1`, keyed by [`GrantKey`]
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
pub struct GrantAdded {
    pub grant_id: Uuid,
    pub role_id: Uuid,
    pub holder: GrantHolder,
    /// Unix milliseconds; `None` leaves the start open.
    pub valid_from_ms: Option<i64>,
    /// Unix milliseconds; `None` leaves the end open.
    pub valid_until_ms: Option<i64>,
}

event!(GrantAdded, 1, GrantKey, grant_id);

/// **Public event**: a grant's validity window changed.
///
/// Published by: `membership` (`SetOrganizationGrantWindow`,
/// `SetGroupGrantWindow`)
/// Consumed by: none yet
/// Route: topic `membership_grant`, type tag `2`, keyed by [`GrantKey`]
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
pub struct GrantChanged {
    pub grant_id: Uuid,
    pub role_id: Uuid,
    pub holder: GrantHolder,
    /// Unix milliseconds; `None` leaves the start open.
    pub valid_from_ms: Option<i64>,
    /// Unix milliseconds; `None` leaves the end open.
    pub valid_until_ms: Option<i64>,
}

event!(GrantChanged, 2, GrantKey, grant_id);

/// **Public event**: a grant is gone.
///
/// Published by: `membership` (`RevokeOrganizationRole`, `RevokeGroupRole`
/// with [`Revoked`](RemovalReason::Revoked); `RemoveGroupMember` with
/// `Revoked` for the group grants removed with the membership; `DeleteRole`
/// with [`RoleDeleted`](RemovalReason::RoleDeleted); the expiry job with
/// [`Expired`](RemovalReason::Expired))
/// Consumed by: none yet
/// Route: topic `membership_grant`, type tag `3`, keyed by [`GrantKey`]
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
pub struct GrantRemoved {
    pub grant_id: Uuid,
    pub role_id: Uuid,
    pub holder: GrantHolder,
    pub reason: RemovalReason,
}

event!(GrantRemoved, 3, GrantKey, grant_id);
