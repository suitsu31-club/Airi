//! The `membership.group_membership` table: direct memberships of
//! subjects. A member of a group also counts as a member of every group
//! above it.

use crate::entities::db::grant::GroupRoleGrantEntity;
use crate::entities::db::group::{GroupEntity, GroupId};
use crate::entities::db::member::MemberEntity;
use crate::entities::db::role::RoleId;
use crate::entities::db::service_account::ServiceAccountEntity;
use crate::entities::db::subject::{
    SubjectEntity, SubjectId, SubjectKind, subject_id, subject_kind,
};
use sqlx::PgConnection;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// A row of `membership.group_membership`, keyed by `(group_id, subject_id)`.
///
/// Outside its validity window the row grants nothing, even before the
/// expiry job removes it. Purging the subject or deleting the group removes
/// it.
#[derive(Debug, Clone)]
pub struct GroupMembershipEntity {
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

impl Entity for GroupMembershipEntity {}

/// A group a subject counts as a member of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffectiveGroup {
    pub group_id: GroupId,
    /// Whether the subject is a direct member, not only through a group
    /// under it.
    pub direct: bool,
}

/// Every group `subject` counts as a member of at `now`: the groups of its
/// memberships open at `now`, and every group above them, each once.
#[derive(Debug)]
pub struct EffectiveGroups {
    pub subject: SubjectId,
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for EffectiveGroups {
    type Effect = (Read<GroupMembershipEntity>, Read<GroupEntity>);
}

impl Execute<PgSource> for EffectiveGroups {
    type Output = Vec<EffectiveGroup>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            EffectiveGroup,
            "sql/effective_groups.sql",
            self.subject as SubjectId,
            self.now,
        )
        .fetch_all(conn)
        .await
    }
}

/// Make `subject` a direct member of `group` within the window. An
/// existing membership is a unique violation; an unknown group or subject a
/// foreign key violation.
#[derive(Debug)]
pub struct InsertGroupMembership {
    pub group: GroupId,
    pub subject: SubjectId,
    /// UTC.
    pub valid_from: Option<PrimitiveDateTime>,
    /// UTC.
    pub valid_until: Option<PrimitiveDateTime>,
}

impl Query for InsertGroupMembership {
    type Effect = Write<GroupMembershipEntity>;
}

impl Execute<PgSource> for InsertGroupMembership {
    type Output = GroupMembershipEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            GroupMembershipEntity,
            r#"INSERT INTO "membership"."group_membership"
                ("group_id", "subject_id", "valid_from", "valid_until")
            VALUES ($1, $2, $3, $4)
            RETURNING "group_id" AS "group_id: GroupId", "subject_id" AS "subject_id: SubjectId",
                "valid_from", "valid_until", "created_at", "noticed_valid_until""#,
            self.group as GroupId,
            self.subject as SubjectId,
            self.valid_from,
            self.valid_until,
        )
        .fetch_one(conn)
        .await
    }
}

/// `subject`'s direct membership in `group`, whatever its window.
#[derive(Debug)]
pub struct FindGroupMembership {
    pub group: GroupId,
    pub subject: SubjectId,
}

impl Query for FindGroupMembership {
    type Effect = Read<GroupMembershipEntity>;
}

impl Execute<PgSource> for FindGroupMembership {
    type Output = Option<GroupMembershipEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            GroupMembershipEntity,
            r#"SELECT "group_id" AS "group_id: GroupId", "subject_id" AS "subject_id: SubjectId",
                "valid_from", "valid_until", "created_at", "noticed_valid_until"
            FROM "membership"."group_membership" WHERE "group_id" = $1 AND "subject_id" = $2"#,
            self.group as GroupId,
            self.subject as SubjectId,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Replace the window of `subject`'s membership in `group`; `None` if there
/// is no such membership.
#[derive(Debug)]
pub struct UpdateGroupMembershipWindow {
    pub group: GroupId,
    pub subject: SubjectId,
    /// UTC.
    pub valid_from: Option<PrimitiveDateTime>,
    /// UTC.
    pub valid_until: Option<PrimitiveDateTime>,
}

impl Query for UpdateGroupMembershipWindow {
    type Effect = Write<GroupMembershipEntity>;
}

impl Execute<PgSource> for UpdateGroupMembershipWindow {
    type Output = Option<GroupMembershipEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            GroupMembershipEntity,
            r#"UPDATE "membership"."group_membership" SET "valid_from" = $3, "valid_until" = $4
            WHERE "group_id" = $1 AND "subject_id" = $2
            RETURNING "group_id" AS "group_id: GroupId", "subject_id" AS "subject_id: SubjectId",
                "valid_from", "valid_until", "created_at", "noticed_valid_until""#,
            self.group as GroupId,
            self.subject as SubjectId,
            self.valid_from,
            self.valid_until,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Remove `subject`'s membership in `group`, with its group-role grants
/// there; `false` if there is no such membership.
#[derive(Debug)]
pub struct DeleteGroupMembership {
    pub group: GroupId,
    pub subject: SubjectId,
}

impl Query for DeleteGroupMembership {
    type Effect = (Write<GroupMembershipEntity>, Write<GroupRoleGrantEntity>);
}

impl Execute<PgSource> for DeleteGroupMembership {
    type Output = bool;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"DELETE FROM "membership"."group_membership"
            WHERE "group_id" = $1 AND "subject_id" = $2"#,
            self.group as GroupId,
            self.subject as SubjectId,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected() > 0)
    }
}

/// A group-role grant, as removing its membership removes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MembershipGrant {
    pub id: Uuid,
    pub role_id: RoleId,
}

/// The group-role grants of `subject`'s membership in `group`.
#[derive(Debug)]
pub struct MembershipGroupGrants {
    pub group: GroupId,
    pub subject: SubjectId,
}

impl Query for MembershipGroupGrants {
    type Effect = Read<GroupRoleGrantEntity>;
}

impl Execute<PgSource> for MembershipGroupGrants {
    type Output = Vec<MembershipGrant>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            MembershipGrant,
            r#"SELECT "id", "role_id" AS "role_id: RoleId" FROM "membership"."group_role_grant"
            WHERE "group_id" = $1 AND "subject_id" = $2"#,
            self.group as GroupId,
            self.subject as SubjectId,
        )
        .fetch_all(conn)
        .await
    }
}

/// A direct membership, with the kind and names of its subject and the
/// group's names.
#[derive(Debug, Clone)]
pub struct GroupMembershipRow {
    pub group_id: GroupId,
    pub subject_id: SubjectId,
    pub subject_kind: SubjectKind,
    /// UTC.
    pub valid_from: Option<PrimitiveDateTime>,
    /// UTC.
    pub valid_until: Option<PrimitiveDateTime>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    pub group_slug: String,
    pub group_name: String,
    /// `None` while an invited member hasn't picked one.
    pub username: Option<String>,
    pub display_name: Option<String>,
}

/// A page of the direct memberships of `group`, whatever their windows,
/// by subject ID descending: those with a subject ID below `before` (all
/// when `None`).
#[derive(Debug)]
pub struct ListGroupMembershipsPage {
    pub group: GroupId,
    pub before: Option<SubjectId>,
    pub limit: i64,
}

impl Query for ListGroupMembershipsPage {
    type Effect = (
        Read<GroupMembershipEntity>,
        Read<SubjectEntity>,
        Read<GroupEntity>,
        Read<MemberEntity>,
        Read<ServiceAccountEntity>,
    );
}

impl Execute<PgSource> for ListGroupMembershipsPage {
    type Output = Vec<GroupMembershipRow>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            GroupMembershipRow,
            "sql/list_group_memberships_page.sql",
            self.group as GroupId,
            self.before.map(|before| before.0),
            self.limit,
        )
        .fetch_all(conn)
        .await
    }
}

/// Every direct membership of `subject`, whatever its window, by group ID.
#[derive(Debug)]
pub struct SubjectMemberships {
    pub subject: SubjectId,
}

impl Query for SubjectMemberships {
    type Effect = (
        Read<GroupMembershipEntity>,
        Read<SubjectEntity>,
        Read<GroupEntity>,
        Read<MemberEntity>,
        Read<ServiceAccountEntity>,
    );
}

impl Execute<PgSource> for SubjectMemberships {
    type Output = Vec<GroupMembershipRow>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            GroupMembershipRow,
            "sql/subject_memberships.sql",
            self.subject as SubjectId,
        )
        .fetch_all(conn)
        .await
    }
}

/// Whether `subject` exists with that kind and isn't deleted (an invited,
/// active or suspended member, or an active or suspended service account):
/// what may join a group.
#[derive(Debug)]
pub struct SubjectIsUndeleted {
    pub subject: rebac::Subject,
}

impl Query for SubjectIsUndeleted {
    type Effect = (
        Read<SubjectEntity>,
        Read<MemberEntity>,
        Read<ServiceAccountEntity>,
    );
}

impl Execute<PgSource> for SubjectIsUndeleted {
    type Output = bool;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let row = sqlx::query_file!(
            "sql/subject_is_undeleted.sql",
            subject_id(self.subject) as SubjectId,
            subject_kind(self.subject) as SubjectKind,
        )
        .fetch_one(conn)
        .await?;
        Ok(row.undeleted)
    }
}
