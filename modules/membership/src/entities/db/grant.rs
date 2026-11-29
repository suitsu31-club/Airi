//! The `membership.organization_role_grant` and `membership.group_role_grant`
//! tables: who holds which role.
//!
//! Outside its validity window a grant grants nothing, even before the
//! expiry job removes it.

use crate::entities::db::group::GroupId;
use crate::entities::db::member::{MemberId, MemberKind};
use crate::entities::db::role::{RoleId, RoleKind};
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::Entity;

/// A row of `membership.organization_role_grant`: an organization-scoped role
/// granted to a member or to a group. A grant on a group reaches the members
/// of that group and of every group under it.
///
/// Exactly one holder is set: `member_id` together with `member_kind`, or
/// `group_id`. A [`Root`](RoleKind::Root) grant is held by a
/// [`Human`](MemberKind::Human) member and has no validity window.
#[derive(Debug, Clone)]
pub struct OrganizationRoleGrantEntity {
    pub id: Uuid,
    pub role_id: RoleId,
    /// The kind of `role_id`, kept here so the database can restrict root.
    pub role_kind: RoleKind,
    pub member_id: Option<MemberId>,
    /// The kind of `member_id`, kept here so the database can restrict root.
    pub member_kind: Option<MemberKind>,
    pub group_id: Option<GroupId>,
    /// UTC; `None` leaves the start open.
    pub valid_from: Option<PrimitiveDateTime>,
    /// UTC, after `valid_from`; `None` leaves the end open.
    pub valid_until: Option<PrimitiveDateTime>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
}

impl Entity for OrganizationRoleGrantEntity {}

/// A row of `membership.group_role_grant`: a group-scoped role held by a
/// direct member of `group_id`, covering that group and every group under
/// it. Removing the membership, or deleting the group, removes the grant.
#[derive(Debug, Clone)]
pub struct GroupRoleGrantEntity {
    pub id: Uuid,
    pub role_id: RoleId,
    pub group_id: GroupId,
    pub member_id: MemberId,
    /// UTC; `None` leaves the start open.
    pub valid_from: Option<PrimitiveDateTime>,
    /// UTC, after `valid_from`; `None` leaves the end open.
    pub valid_until: Option<PrimitiveDateTime>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
}

impl Entity for GroupRoleGrantEntity {}
