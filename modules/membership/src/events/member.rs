//! Topic `membership_member`: a member's lifecycle.
//!
//! Every event is **public**, published by `membership` (`MemberService`,
//! `InvitationService` for the members invitations create and withdraw, and
//! the purge jobs for [`MemberPurged`]). `auth` and `connection` (webhooks)
//! consume the topic.

use super::event;
use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::hash::DefaultHasher;
use uuid::Uuid;
use wakuwaku::iggy::{IggySuperPartitionName, PartitionKey};

/// Routes events of one member (by its ID) to `membership_member`.
/// `DefaultHasher` is stable while every publisher uses the pinned toolchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MemberKey(pub Uuid);

impl PartitionKey for MemberKey {
    type PartitionMerge = DefaultHasher;
    const SUPER_PARTITION_NAME: IggySuperPartitionName =
        IggySuperPartitionName("membership_member");
}

/// **Public event**: a member was created, active or invited.
///
/// Published by: `membership` (`CreateMember`; `InvitationService` for an
/// invited one)
/// Consumed by: `connection` (`WebhookFanOut`: `member.created`)
/// Route: topic `membership_member`, type tag `1`, keyed by [`MemberKey`]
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
pub struct MemberCreated {
    pub member_id: Uuid,
    /// Created by an invitation, not yet active.
    pub invited: bool,
}

event!(MemberCreated, 1, MemberKey, member_id);

/// **Public event**: an invited member finished enrolment and is active.
///
/// Published by: `membership` (`ActivateMember`)
/// Consumed by: `connection` (`WebhookFanOut`: `member.activated`)
/// Route: topic `membership_member`, type tag `2`, keyed by [`MemberKey`]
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
pub struct MemberActivated {
    pub member_id: Uuid,
}

event!(MemberActivated, 2, MemberKey, member_id);

/// **Public event**: a member's profile, username or contact addresses
/// changed.
///
/// Published by: `membership` (`UpdateMemberProfile`, `ChangeMemberUsername`
/// and the contact address operations)
/// Consumed by: `connection` (`WebhookFanOut`: `member.updated`)
/// Route: topic `membership_member`, type tag `3`, keyed by [`MemberKey`]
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
pub struct MemberUpdated {
    pub member_id: Uuid,
}

event!(MemberUpdated, 3, MemberKey, member_id);

/// **Public event**: a member was suspended; every check is denied.
///
/// Published by: `membership` (`SuspendMember`)
/// Consumed by: `auth` (ends the member's sessions), then `connection`
/// (`WebhookFanOut`: `member.suspended`)
/// Route: topic `membership_member`, type tag `4`, keyed by [`MemberKey`]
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
pub struct MemberSuspended {
    pub member_id: Uuid,
}

event!(MemberSuspended, 4, MemberKey, member_id);

/// **Public event**: a suspended member is active again.
///
/// Published by: `membership` (`ReinstateMember`)
/// Consumed by: `connection` (`WebhookFanOut`: `member.reinstated`)
/// Route: topic `membership_member`, type tag `5`, keyed by [`MemberKey`]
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
pub struct MemberReinstated {
    pub member_id: Uuid,
}

event!(MemberReinstated, 5, MemberKey, member_id);

/// **Public event**: a member was deleted. It stays restorable until
/// `purge_after_unix_ms`, then [`MemberPurged`] follows.
///
/// Published by: `membership` (`DeleteMember`)
/// Consumed by: `auth` (ends the member's sessions), then `connection`
/// (`WebhookFanOut`: `member.deleted`)
/// Route: topic `membership_member`, type tag `6`, keyed by [`MemberKey`]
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
pub struct MemberDeleted {
    pub member_id: Uuid,
    /// Unix milliseconds after which the purge job may delete the member.
    pub purge_after_unix_ms: i64,
}

event!(MemberDeleted, 6, MemberKey, member_id);

/// **Public event**: a deleted member was restored, and is active again.
///
/// Published by: `membership` (`RestoreMember`)
/// Consumed by: `connection` (`WebhookFanOut`: `member.restored`)
/// Route: topic `membership_member`, type tag `7`, keyed by [`MemberKey`]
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
pub struct MemberRestored {
    pub member_id: Uuid,
}

event!(MemberRestored, 7, MemberKey, member_id);

/// **Public event**: the member's row is gone, with its contact addresses,
/// memberships and grants. Consumers delete what they keep for the member.
///
/// Published by: `membership` (the purge jobs, and `InvitationService`'s
/// `RevokeInvitation`)
/// Consumed by: `connection` (`WebhookFanOut`: `member.purged`)
/// Route: topic `membership_member`, type tag `8`, keyed by [`MemberKey`]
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
pub struct MemberPurged {
    pub member_id: Uuid,
}

event!(MemberPurged, 8, MemberKey, member_id);
