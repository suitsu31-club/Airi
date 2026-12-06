//! The `membership.organization_role_grant` and `membership.group_role_grant`
//! tables: who holds which role.
//!
//! Outside its validity window a grant grants nothing, even before the
//! expiry job removes it.

use crate::entities::db::group::{GroupEntity, GroupId};
use crate::entities::db::group_membership::GroupMembershipEntity;
use crate::entities::db::member::{MemberEntity, MemberId};
use crate::entities::db::permission::PermissionName;
use crate::entities::db::role::{RoleEntity, RoleId, RoleKind, RolePermissionEntity};
use crate::entities::db::service_account::ServiceAccountEntity;
use crate::entities::db::subject::{SubjectEntity, SubjectId, SubjectKind};
use sqlx::PgConnection;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// A row of `membership.organization_role_grant`: an organization-scoped role
/// granted to a subject or to a group. A grant on a group reaches the
/// members of that group and of every group under it.
///
/// Exactly one holder is set: `subject_id` together with `subject_kind`, or
/// `group_id`. A [`Root`](RoleKind::Root) or [`Secret`](RoleKind::Secret)
/// grant is held by a [`Member`](SubjectKind::Member) and has no validity
/// window.
#[derive(Debug, Clone)]
pub struct OrganizationRoleGrantEntity {
    pub id: Uuid,
    pub role_id: RoleId,
    /// The kind of `role_id`, kept here so the database can restrict root
    /// and secret.
    pub role_kind: RoleKind,
    pub subject_id: Option<SubjectId>,
    /// The kind of `subject_id`, kept here so the database can restrict
    /// root and secret.
    pub subject_kind: Option<SubjectKind>,
    pub group_id: Option<GroupId>,
    /// UTC; `None` leaves the start open.
    pub valid_from: Option<PrimitiveDateTime>,
    /// UTC, after `valid_from`; `None` leaves the end open.
    pub valid_until: Option<PrimitiveDateTime>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC: the `valid_until` the last expiry notice announced; `None`
    /// before the first.
    pub noticed_valid_until: Option<PrimitiveDateTime>,
}

impl Entity for OrganizationRoleGrantEntity {}

/// A row of `membership.group_role_grant`: a group-scoped role held by a
/// direct member of `group_id`, covering that group and every group under
/// it. Removing the membership, deleting the group, or purging the subject
/// removes the grant.
#[derive(Debug, Clone)]
pub struct GroupRoleGrantEntity {
    pub id: Uuid,
    pub role_id: RoleId,
    pub group_id: GroupId,
    pub subject_id: SubjectId,
    /// UTC; `None` leaves the start open.
    pub valid_from: Option<PrimitiveDateTime>,
    /// UTC, after `valid_from`; `None` leaves the end open.
    pub valid_until: Option<PrimitiveDateTime>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC: the `valid_until` the last expiry notice announced; `None`
    /// before the first.
    pub noticed_valid_until: Option<PrimitiveDateTime>,
}

impl Entity for GroupRoleGrantEntity {}

/// An organization role a subject holds, with one of its permissions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrganizationPermissionRow {
    pub role_kind: RoleKind,
    /// `None` for a role without permissions (root and secret always).
    pub permission_name: Option<PermissionName>,
}

/// The organization roles `subject` holds at `now`, one row per permission:
/// grants open at `now` held by the subject itself, or by a group it counts
/// as a member of at `now` (see
/// [`EffectiveGroups`](crate::entities::db::group_membership::EffectiveGroups)).
#[derive(Debug)]
pub struct SubjectOrganizationPermissions {
    pub subject: SubjectId,
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for SubjectOrganizationPermissions {
    type Effect = (
        Read<OrganizationRoleGrantEntity>,
        Read<RolePermissionEntity>,
        Read<GroupMembershipEntity>,
        Read<GroupEntity>,
    );
}

impl Execute<PgSource> for SubjectOrganizationPermissions {
    type Output = Vec<OrganizationPermissionRow>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            OrganizationPermissionRow,
            "sql/subject_organization_permissions.sql",
            self.subject as SubjectId,
            self.now,
        )
        .fetch_all(conn)
        .await
    }
}

/// A group permission a subject holds, and the group it is anchored at: it
/// covers that group and every group under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupPermissionRow {
    pub group_id: GroupId,
    pub permission_name: PermissionName,
}

/// The group permissions `subject` holds at `now`: its group-role grants
/// open at `now` whose membership is open at `now` too.
#[derive(Debug)]
pub struct SubjectGroupPermissions {
    pub subject: SubjectId,
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for SubjectGroupPermissions {
    type Effect = (
        Read<GroupRoleGrantEntity>,
        Read<GroupMembershipEntity>,
        Read<RolePermissionEntity>,
    );
}

impl Execute<PgSource> for SubjectGroupPermissions {
    type Output = Vec<GroupPermissionRow>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            GroupPermissionRow,
            "sql/subject_group_permissions.sql",
            self.subject as SubjectId,
            self.now,
        )
        .fetch_all(conn)
        .await
    }
}

/// The first moment after `now` at which a window that can change
/// `subject`'s permissions opens or closes; `None` if there is none. Covers
/// the subject's memberships, its own grants of both kinds, and the
/// organization grants on every group above any of its memberships,
/// whatever their windows.
#[derive(Debug)]
pub struct SubjectAuthzNextBoundary {
    pub subject: SubjectId,
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for SubjectAuthzNextBoundary {
    type Effect = (
        Read<GroupMembershipEntity>,
        Read<GroupEntity>,
        Read<OrganizationRoleGrantEntity>,
        Read<GroupRoleGrantEntity>,
    );
}

impl Execute<PgSource> for SubjectAuthzNextBoundary {
    type Output = Option<PrimitiveDateTime>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let row = sqlx::query_file!(
            "sql/subject_authz_next_boundary.sql",
            self.subject as SubjectId,
            self.now,
        )
        .fetch_one(conn)
        .await?;
        Ok(row.next)
    }
}

/// Grant `role` (of kind `role_kind`) to one holder: `subject_id` with
/// `subject_kind`, or `group_id`. Fails with a unique violation when the
/// holder already holds the role, and a foreign key violation when the role
/// isn't organization-scoped or the holder doesn't exist.
#[derive(Debug)]
pub struct InsertOrganizationGrant {
    pub id: Uuid,
    pub role: RoleId,
    pub role_kind: RoleKind,
    pub subject_id: Option<SubjectId>,
    pub subject_kind: Option<SubjectKind>,
    pub group_id: Option<GroupId>,
    /// UTC.
    pub valid_from: Option<PrimitiveDateTime>,
    /// UTC.
    pub valid_until: Option<PrimitiveDateTime>,
}

impl Query for InsertOrganizationGrant {
    type Effect = Write<OrganizationRoleGrantEntity>;
}

impl Execute<PgSource> for InsertOrganizationGrant {
    type Output = OrganizationRoleGrantEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            OrganizationRoleGrantEntity,
            r#"INSERT INTO "membership"."organization_role_grant"
                   ("id", "role_id", "role_kind", "subject_id", "subject_kind", "group_id",
                    "valid_from", "valid_until")
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
               RETURNING "id", "role_id" AS "role_id: RoleId", "role_kind" AS "role_kind: RoleKind",
                   "subject_id" AS "subject_id: SubjectId",
                   "subject_kind" AS "subject_kind: SubjectKind",
                   "group_id" AS "group_id: GroupId", "valid_from", "valid_until", "created_at",
                   "noticed_valid_until""#,
            self.id,
            self.role as RoleId,
            self.role_kind as RoleKind,
            self.subject_id as Option<SubjectId>,
            self.subject_kind as Option<SubjectKind>,
            self.group_id as Option<GroupId>,
            self.valid_from,
            self.valid_until,
        )
        .fetch_one(conn)
        .await
    }
}

/// The grant of `role` to one holder (`subject_id` or `group_id`, the other
/// `None`), locked for update.
#[derive(Debug)]
pub struct FindOrganizationGrant {
    pub role: RoleId,
    pub subject_id: Option<SubjectId>,
    pub group_id: Option<GroupId>,
}

impl Query for FindOrganizationGrant {
    type Effect = Write<OrganizationRoleGrantEntity>;
}

impl Execute<PgSource> for FindOrganizationGrant {
    type Output = Option<OrganizationRoleGrantEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            OrganizationRoleGrantEntity,
            r#"SELECT "id", "role_id" AS "role_id: RoleId", "role_kind" AS "role_kind: RoleKind",
                   "subject_id" AS "subject_id: SubjectId",
                   "subject_kind" AS "subject_kind: SubjectKind",
                   "group_id" AS "group_id: GroupId", "valid_from", "valid_until", "created_at",
                   "noticed_valid_until"
               FROM "membership"."organization_role_grant"
               WHERE "role_id" = $1 AND "subject_id" IS NOT DISTINCT FROM $2
                   AND "group_id" IS NOT DISTINCT FROM $3
               FOR UPDATE"#,
            self.role as RoleId,
            self.subject_id as Option<SubjectId>,
            self.group_id as Option<GroupId>,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Set the validity window of the organization grant `id`. `None` when it
/// doesn't exist.
#[derive(Debug)]
pub struct SetOrganizationGrantWindow {
    pub id: Uuid,
    /// UTC.
    pub valid_from: Option<PrimitiveDateTime>,
    /// UTC.
    pub valid_until: Option<PrimitiveDateTime>,
}

impl Query for SetOrganizationGrantWindow {
    type Effect = Write<OrganizationRoleGrantEntity>;
}

impl Execute<PgSource> for SetOrganizationGrantWindow {
    type Output = Option<OrganizationRoleGrantEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            OrganizationRoleGrantEntity,
            r#"UPDATE "membership"."organization_role_grant"
               SET "valid_from" = $2, "valid_until" = $3 WHERE "id" = $1
               RETURNING "id", "role_id" AS "role_id: RoleId", "role_kind" AS "role_kind: RoleKind",
                   "subject_id" AS "subject_id: SubjectId",
                   "subject_kind" AS "subject_kind: SubjectKind",
                   "group_id" AS "group_id: GroupId", "valid_from", "valid_until", "created_at",
                   "noticed_valid_until""#,
            self.id,
            self.valid_from,
            self.valid_until,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Delete the organization grant `id`. Rows deleted.
#[derive(Debug)]
pub struct DeleteOrganizationGrant {
    pub id: Uuid,
}

impl Query for DeleteOrganizationGrant {
    type Effect = Write<OrganizationRoleGrantEntity>;
}

impl Execute<PgSource> for DeleteOrganizationGrant {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"DELETE FROM "membership"."organization_role_grant" WHERE "id" = $1"#,
            self.id,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// Every organization grant of `role`.
#[derive(Debug)]
pub struct OrganizationGrantsOfRole {
    pub role: RoleId,
}

impl Query for OrganizationGrantsOfRole {
    type Effect = Read<OrganizationRoleGrantEntity>;
}

impl Execute<PgSource> for OrganizationGrantsOfRole {
    type Output = Vec<OrganizationRoleGrantEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            OrganizationRoleGrantEntity,
            r#"SELECT "id", "role_id" AS "role_id: RoleId", "role_kind" AS "role_kind: RoleKind",
                   "subject_id" AS "subject_id: SubjectId",
                   "subject_kind" AS "subject_kind: SubjectKind",
                   "group_id" AS "group_id: GroupId", "valid_from", "valid_until", "created_at",
                   "noticed_valid_until"
               FROM "membership"."organization_role_grant" WHERE "role_id" = $1"#,
            self.role as RoleId,
        )
        .fetch_all(conn)
        .await
    }
}

/// One page of organization grants, newest first, optionally only of
/// `role`, of the subject `subject_id`, or of the group `group_id`.
#[derive(Debug)]
pub struct ListOrganizationGrants {
    pub role: Option<RoleId>,
    pub subject_id: Option<SubjectId>,
    pub group_id: Option<GroupId>,
    /// Only grants with an ID below this one; `None` for the first page.
    pub before: Option<Uuid>,
    pub limit: i64,
}

impl Query for ListOrganizationGrants {
    type Effect = Read<OrganizationRoleGrantEntity>;
}

impl Execute<PgSource> for ListOrganizationGrants {
    type Output = Vec<OrganizationRoleGrantEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            OrganizationRoleGrantEntity,
            "sql/list_organization_grants.sql",
            self.role as Option<RoleId>,
            self.subject_id as Option<SubjectId>,
            self.group_id as Option<GroupId>,
            self.before,
            self.limit,
        )
        .fetch_all(conn)
        .await
    }
}

/// A group grant with the kind of its subject.
#[derive(Debug, Clone)]
pub struct GroupGrantRow {
    pub id: Uuid,
    pub role_id: RoleId,
    pub group_id: GroupId,
    pub subject_id: SubjectId,
    pub subject_kind: SubjectKind,
    /// UTC.
    pub valid_from: Option<PrimitiveDateTime>,
    /// UTC.
    pub valid_until: Option<PrimitiveDateTime>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
}

/// Grant the group role `role` to `subject` in `group`. Fails with a unique
/// violation when it already holds it, and a foreign key violation when the
/// role isn't group-scoped or `subject` isn't a direct member of `group`.
#[derive(Debug)]
pub struct InsertGroupGrant {
    pub id: Uuid,
    pub role: RoleId,
    pub group: GroupId,
    pub subject: SubjectId,
    /// UTC.
    pub valid_from: Option<PrimitiveDateTime>,
    /// UTC.
    pub valid_until: Option<PrimitiveDateTime>,
}

impl Query for InsertGroupGrant {
    type Effect = Write<GroupRoleGrantEntity>;
}

impl Execute<PgSource> for InsertGroupGrant {
    type Output = GroupRoleGrantEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            GroupRoleGrantEntity,
            r#"INSERT INTO "membership"."group_role_grant"
                   ("id", "role_id", "group_id", "subject_id", "valid_from", "valid_until")
               VALUES ($1, $2, $3, $4, $5, $6)
               RETURNING "id", "role_id" AS "role_id: RoleId", "group_id" AS "group_id: GroupId",
                   "subject_id" AS "subject_id: SubjectId", "valid_from", "valid_until",
                   "created_at", "noticed_valid_until""#,
            self.id,
            self.role as RoleId,
            self.group as GroupId,
            self.subject as SubjectId,
            self.valid_from,
            self.valid_until,
        )
        .fetch_one(conn)
        .await
    }
}

/// The grant of the group role `role` to `subject` in `group`, locked for
/// update.
#[derive(Debug)]
pub struct FindGroupGrant {
    pub role: RoleId,
    pub group: GroupId,
    pub subject: SubjectId,
}

impl Query for FindGroupGrant {
    type Effect = Write<GroupRoleGrantEntity>;
}

impl Execute<PgSource> for FindGroupGrant {
    type Output = Option<GroupRoleGrantEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            GroupRoleGrantEntity,
            r#"SELECT "id", "role_id" AS "role_id: RoleId", "group_id" AS "group_id: GroupId",
                   "subject_id" AS "subject_id: SubjectId", "valid_from", "valid_until",
                   "created_at", "noticed_valid_until"
               FROM "membership"."group_role_grant"
               WHERE "role_id" = $1 AND "group_id" = $2 AND "subject_id" = $3
               FOR UPDATE"#,
            self.role as RoleId,
            self.group as GroupId,
            self.subject as SubjectId,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Set the validity window of the group grant `id`. `None` when it doesn't
/// exist.
#[derive(Debug)]
pub struct SetGroupGrantWindow {
    pub id: Uuid,
    /// UTC.
    pub valid_from: Option<PrimitiveDateTime>,
    /// UTC.
    pub valid_until: Option<PrimitiveDateTime>,
}

impl Query for SetGroupGrantWindow {
    type Effect = Write<GroupRoleGrantEntity>;
}

impl Execute<PgSource> for SetGroupGrantWindow {
    type Output = Option<GroupRoleGrantEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            GroupRoleGrantEntity,
            r#"UPDATE "membership"."group_role_grant"
               SET "valid_from" = $2, "valid_until" = $3 WHERE "id" = $1
               RETURNING "id", "role_id" AS "role_id: RoleId", "group_id" AS "group_id: GroupId",
                   "subject_id" AS "subject_id: SubjectId", "valid_from", "valid_until",
                   "created_at", "noticed_valid_until""#,
            self.id,
            self.valid_from,
            self.valid_until,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Delete the group grant `id`. Rows deleted.
#[derive(Debug)]
pub struct DeleteGroupGrant {
    pub id: Uuid,
}

impl Query for DeleteGroupGrant {
    type Effect = Write<GroupRoleGrantEntity>;
}

impl Execute<PgSource> for DeleteGroupGrant {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"DELETE FROM "membership"."group_role_grant" WHERE "id" = $1"#,
            self.id,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// Every group grant of `role`.
#[derive(Debug)]
pub struct GroupGrantsOfRole {
    pub role: RoleId,
}

impl Query for GroupGrantsOfRole {
    type Effect = (Read<GroupRoleGrantEntity>, Read<SubjectEntity>);
}

impl Execute<PgSource> for GroupGrantsOfRole {
    type Output = Vec<GroupGrantRow>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            GroupGrantRow,
            "sql/group_grants_of_role.sql",
            self.role as RoleId,
        )
        .fetch_all(conn)
        .await
    }
}

/// A group grant with the kind and names of its subject and the names of its
/// role and group.
#[derive(Debug, Clone)]
pub struct NamedGroupGrantRow {
    pub id: Uuid,
    pub role_id: RoleId,
    pub group_id: GroupId,
    pub subject_id: SubjectId,
    pub subject_kind: SubjectKind,
    /// UTC.
    pub valid_from: Option<PrimitiveDateTime>,
    /// UTC.
    pub valid_until: Option<PrimitiveDateTime>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    pub role_name: String,
    pub group_name: String,
    /// `None` while an invited member hasn't picked one.
    pub username: Option<String>,
    pub display_name: Option<String>,
}

/// One page of group grants, newest first, optionally only in `group` or
/// of `subject`.
#[derive(Debug)]
pub struct ListGroupGrants {
    pub group: Option<GroupId>,
    pub subject: Option<SubjectId>,
    /// Only grants with an ID below this one; `None` for the first page.
    pub before: Option<Uuid>,
    pub limit: i64,
}

impl Query for ListGroupGrants {
    type Effect = (
        Read<GroupRoleGrantEntity>,
        Read<SubjectEntity>,
        Read<RoleEntity>,
        Read<GroupEntity>,
        Read<MemberEntity>,
        Read<ServiceAccountEntity>,
    );
}

impl Execute<PgSource> for ListGroupGrants {
    type Output = Vec<NamedGroupGrantRow>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            NamedGroupGrantRow,
            "sql/list_group_grants.sql",
            self.group as Option<GroupId>,
            self.subject as Option<SubjectId>,
            self.before,
            self.limit,
        )
        .fetch_all(conn)
        .await
    }
}

/// An organization grant with the names of its role and holding group.
#[derive(Debug, Clone)]
pub struct NamedOrganizationGrantRow {
    pub id: Uuid,
    pub role_id: RoleId,
    pub role_name: String,
    pub subject_id: Option<SubjectId>,
    pub subject_kind: Option<SubjectKind>,
    pub group_id: Option<GroupId>,
    /// Set when a group holds it.
    pub group_name: Option<String>,
    /// UTC.
    pub valid_from: Option<PrimitiveDateTime>,
    /// UTC.
    pub valid_until: Option<PrimitiveDateTime>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
}

/// The organization grants `subject` holds, whatever their windows: those
/// granted to it, and those granted to a group it counts as a member of at
/// `now` (one of its memberships open at `now`, or a group above one).
/// Newest first.
#[derive(Debug)]
pub struct ListSubjectOrganizationGrants {
    pub subject: SubjectId,
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for ListSubjectOrganizationGrants {
    type Effect = (
        Read<OrganizationRoleGrantEntity>,
        Read<RoleEntity>,
        Read<GroupMembershipEntity>,
        Read<GroupEntity>,
    );
}

impl Execute<PgSource> for ListSubjectOrganizationGrants {
    type Output = Vec<NamedOrganizationGrantRow>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            NamedOrganizationGrantRow,
            "sql/list_subject_organization_grants.sql",
            self.subject as SubjectId,
            self.now,
        )
        .fetch_all(conn)
        .await
    }
}

/// Whether `subject` holds any of `roles` at `now`: an organization role
/// granted to it or to a group it counts as a member of, or a group role in
/// a group it is a direct member of, with every window open at `now`.
#[derive(Debug)]
pub struct SubjectHoldsAnyRole {
    pub subject: SubjectId,
    pub roles: Vec<RoleId>,
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for SubjectHoldsAnyRole {
    type Effect = (
        Read<OrganizationRoleGrantEntity>,
        Read<GroupRoleGrantEntity>,
        Read<GroupMembershipEntity>,
        Read<GroupEntity>,
    );
}

impl Execute<PgSource> for SubjectHoldsAnyRole {
    type Output = bool;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let roles: Vec<Uuid> = self.roles.into_iter().map(|role| role.0).collect();
        sqlx::query_file_scalar!(
            "sql/subject_holds_any_role.sql",
            self.subject as SubjectId,
            self.now,
            &roles[..],
        )
        .fetch_one(conn)
        .await
    }
}

/// Every role `subject` holds at `now`, each once, by ID: organization
/// roles granted to it or to a group it counts as a member of, and group
/// roles in a group it is a direct member of, with every window open at
/// `now` (the roles [`SubjectHoldsAnyRole`] looks for).
#[derive(Debug)]
pub struct SubjectRoles {
    pub subject: SubjectId,
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for SubjectRoles {
    type Effect = (
        Read<OrganizationRoleGrantEntity>,
        Read<GroupRoleGrantEntity>,
        Read<GroupMembershipEntity>,
        Read<GroupEntity>,
    );
}

impl Execute<PgSource> for SubjectRoles {
    type Output = Vec<RoleId>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_scalar!("sql/subject_roles.sql", self.subject as SubjectId, self.now,)
            .fetch_all(conn)
            .await
    }
}

/// The active members who hold the organization permission `permission` at
/// `now`: root holders, and holders of a role with it, each once. A grant
/// counts as the resolver counts it: within its window, held by the member
/// or by a group it counts as a member of.
#[derive(Debug)]
pub struct OrganizationPermissionHolders {
    /// UTC.
    pub now: PrimitiveDateTime,
    pub permission: &'static str,
}

impl Query for OrganizationPermissionHolders {
    type Effect = (
        Read<OrganizationRoleGrantEntity>,
        Read<RolePermissionEntity>,
        Read<GroupEntity>,
        Read<GroupMembershipEntity>,
        Read<MemberEntity>,
    );
}

impl Execute<PgSource> for OrganizationPermissionHolders {
    type Output = Vec<MemberId>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_scalar!(
            "sql/organization_permission_holders.sql",
            self.now,
            self.permission,
        )
        .fetch_all(conn)
        .await
    }
}
