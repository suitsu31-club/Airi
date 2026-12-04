//! Topic `membership_group`: a group's place in the tree, and its
//! memberships.
//!
//! Every event is **public**, published by `membership` (`GroupService`,
//! the expiry job for an expired [`GroupMemberRemoved`], and the
//! expiry-notice job for [`MembershipExpiring`]). `notification` consumes
//! [`MembershipExpiring`]; the others have no consumer yet.

use super::{EventSubject, RemovalReason, event};
use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::hash::DefaultHasher;
use uuid::Uuid;
use wakuwaku::iggy::{IggySuperPartitionName, PartitionKey};

/// Routes events of one group (by its ID) to `membership_group`.
/// `DefaultHasher` is stable while every publisher uses the pinned toolchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GroupKey(pub Uuid);

impl PartitionKey for GroupKey {
    type PartitionMerge = DefaultHasher;
    const SUPER_PARTITION_NAME: IggySuperPartitionName = IggySuperPartitionName("membership_group");
}

/// **Public event**: a group was created.
///
/// Published by: `membership` (`CreateGroup`)
/// Consumed by: none yet
/// Route: topic `membership_group`, type tag `1`, keyed by [`GroupKey`]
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
pub struct GroupCreated {
    pub group_id: Uuid,
    /// `None` for a top-level group.
    pub parent_id: Option<Uuid>,
}

event!(GroupCreated, 1, GroupKey, group_id);

/// **Public event**: a group's slug, name or description changed.
///
/// Published by: `membership` (`UpdateGroup`)
/// Consumed by: none yet
/// Route: topic `membership_group`, type tag `2`, keyed by [`GroupKey`]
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
pub struct GroupUpdated {
    pub group_id: Uuid,
}

event!(GroupUpdated, 2, GroupKey, group_id);

/// **Public event**: a group moved under another parent, with its subtree.
///
/// Published by: `membership` (`MoveGroup`)
/// Consumed by: none yet
/// Route: topic `membership_group`, type tag `3`, keyed by [`GroupKey`]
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
pub struct GroupMoved {
    pub group_id: Uuid,
    /// The old parent; `None` for top level.
    pub from: Option<Uuid>,
    /// The new parent; `None` for top level.
    pub to: Option<Uuid>,
}

event!(GroupMoved, 3, GroupKey, group_id);

/// **Public event**: a group was deleted, with its memberships and the
/// grants on it.
///
/// Published by: `membership` (`DeleteGroup`)
/// Consumed by: none yet
/// Route: topic `membership_group`, type tag `4`, keyed by [`GroupKey`]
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
pub struct GroupDeleted {
    pub group_id: Uuid,
}

event!(GroupDeleted, 4, GroupKey, group_id);

/// **Public event**: a subject became a direct member of a group.
///
/// Published by: `membership` (`AddGroupMember`)
/// Consumed by: none yet
/// Route: topic `membership_group`, type tag `5`, keyed by [`GroupKey`]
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
pub struct GroupMemberAdded {
    pub group_id: Uuid,
    pub subject: EventSubject,
    /// Unix milliseconds; `None` leaves the start open.
    pub valid_from_ms: Option<i64>,
    /// Unix milliseconds; `None` leaves the end open.
    pub valid_until_ms: Option<i64>,
}

event!(GroupMemberAdded, 5, GroupKey, group_id);

/// **Public event**: a membership's validity window changed.
///
/// Published by: `membership` (`SetGroupMembershipWindow`)
/// Consumed by: none yet
/// Route: topic `membership_group`, type tag `6`, keyed by [`GroupKey`]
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
pub struct GroupMembershipChanged {
    pub group_id: Uuid,
    pub subject: EventSubject,
    /// Unix milliseconds; `None` leaves the start open.
    pub valid_from_ms: Option<i64>,
    /// Unix milliseconds; `None` leaves the end open.
    pub valid_until_ms: Option<i64>,
}

event!(GroupMembershipChanged, 6, GroupKey, group_id);

/// **Public event**: a direct membership is gone, with the subject's group
/// grants there (each announced by its own `GrantRemoved`).
///
/// Published by: `membership` (`RemoveGroupMember` with
/// [`Removed`](RemovalReason::Removed), the expiry job with
/// [`Expired`](RemovalReason::Expired))
/// Consumed by: none yet
/// Route: topic `membership_group`, type tag `7`, keyed by [`GroupKey`]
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
pub struct GroupMemberRemoved {
    pub group_id: Uuid,
    pub subject: EventSubject,
    pub reason: RemovalReason,
}

event!(GroupMemberRemoved, 7, GroupKey, group_id);

/// **Public event**: a direct membership's window closes within the notice
/// period (`@membership/lifecycle` `expiry_notice_days`). Published once
/// per end: moving `valid_until` makes the new end due in turn.
///
/// Published by: `membership` (the expiry-notice job,
/// `AnnounceExpiringWindows`)
/// Consumed by: `notification` (`NotifyMembershipExpiring`)
/// Route: topic `membership_group`, type tag `8`, keyed by [`GroupKey`]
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
pub struct MembershipExpiring {
    pub group_id: Uuid,
    /// The group's name when the job ran.
    pub group_name: String,
    pub subject: EventSubject,
    /// Unix milliseconds: when the membership ends.
    pub valid_until_ms: i64,
}

event!(MembershipExpiring, 8, GroupKey, group_id);
