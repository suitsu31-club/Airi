//! Topic `membership_group`: a group's place in the tree, its memberships,
//! and the requests to join it.
//!
//! Every event is **public**, published by `membership` (`GroupService`,
//! `JoinRequestService`, the expiry job for an expired
//! [`GroupMemberRemoved`], the expiry-notice job for [`MembershipExpiring`],
//! and the join-request job for an expired [`JoinRequestDecided`]).
//! `notification` consumes [`MembershipExpiring`], [`JoinRequestSubmitted`]
//! and [`JoinRequestDecided`]; `connection` (webhooks) consumes the
//! membership changes; the group events have no consumer yet.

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
/// Published by: `membership` (`AddGroupMember`, `ApproveJoinRequest`)
/// Consumed by: `connection` (`WebhookFanOut`: `group_member.added`)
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
/// Consumed by: `connection` (`WebhookFanOut`: `group_member.changed`)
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
/// Consumed by: `connection` (`WebhookFanOut`: `group_member.removed`)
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

/// **Public event**: a member asked to join a group.
///
/// Published by: `membership` (`SubmitJoinRequest`)
/// Consumed by: `notification` (`NotifyJoinRequestSubmitted`)
/// Route: topic `membership_group`, type tag `9`, keyed by [`GroupKey`]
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
pub struct JoinRequestSubmitted {
    pub request_id: Uuid,
    pub group_id: Uuid,
    /// The group's name when the request was submitted.
    pub group_name: String,
    /// The member asking to join.
    pub member_id: Uuid,
    /// The member's display name when the request was submitted.
    pub member_name: Option<String>,
    /// Unix milliseconds from which it can't be decided.
    pub expires_at_ms: i64,
}

event!(JoinRequestSubmitted, 9, GroupKey, group_id);

/// How a join request closed.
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
pub enum JoinRequestOutcome {
    /// The member is a direct member of the group now.
    Approved,
    Rejected,
    /// Nobody decided before it expired.
    Expired,
}

/// **Public event**: a join request closed: approved, rejected, or expired.
/// Published once per request.
///
/// Published by: `membership` (`ApproveJoinRequest`, `RejectJoinRequest`,
/// the join-request job `ExpireJoinRequests`)
/// Consumed by: `notification` (`NotifyJoinRequestDecided`)
/// Route: topic `membership_group`, type tag `10`, keyed by [`GroupKey`]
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
pub struct JoinRequestDecided {
    pub request_id: Uuid,
    pub group_id: Uuid,
    /// The group's name when the request closed.
    pub group_name: String,
    /// The member who asked to join.
    pub member_id: Uuid,
    pub outcome: JoinRequestOutcome,
}

event!(JoinRequestDecided, 10, GroupKey, group_id);
