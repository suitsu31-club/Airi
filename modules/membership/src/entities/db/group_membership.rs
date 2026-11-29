//! The `membership.group_membership` table: direct memberships. A member of
//! a group also counts as a member of every group above it.

use crate::entities::db::group::GroupId;
use crate::entities::db::member::MemberId;
use time::PrimitiveDateTime;
use wakuwaku::entity::Entity;

/// A row of `membership.group_membership`, keyed by `(group_id, member_id)`.
///
/// Outside its validity window the row grants nothing, even before the
/// expiry job removes it.
#[derive(Debug, Clone)]
pub struct GroupMembershipEntity {
    pub group_id: GroupId,
    pub member_id: MemberId,
    /// UTC; `None` leaves the start open.
    pub valid_from: Option<PrimitiveDateTime>,
    /// UTC, after `valid_from`; `None` leaves the end open.
    pub valid_until: Option<PrimitiveDateTime>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
}

impl Entity for GroupMembershipEntity {}
