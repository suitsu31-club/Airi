//! The `membership.group` table: groups form a forest, one parent each and
//! at most 7 levels deep.

use crate::entities::db::access_rule::AccessRuleGroupEntity;
use crate::entities::db::grant::{GroupRoleGrantEntity, OrganizationRoleGrantEntity};
use crate::entities::db::group_membership::GroupMembershipEntity;
use crate::entities::db::invitation::InvitationEntity;
use crate::entities::db::invitation_tree::InvitationTreeEntity;
use crate::entities::db::join_request::JoinRequestEntity;
use crate::entities::db::role::RolePermissionEntity;
use crate::entities::db::subject::SubjectId;
use sqlx::PgConnection;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// How deep the forest may grow: a top-level group has depth 1.
pub const MAX_GROUP_DEPTH: usize = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct GroupId(pub Uuid);

impl GroupId {
    /// A fresh, time-ordered ID.
    pub fn generate() -> Self {
        Self(Uuid::now_v7())
    }
}

/// A row of `membership.group`.
///
/// A group with child groups cannot be deleted; deleting a group removes its
/// memberships and the grants on it.
#[derive(Debug, Clone)]
pub struct GroupEntity {
    pub id: GroupId,
    /// Unique across all groups; the `/g/{slug}` path segment, with the
    /// username rule. May be renamed.
    pub slug: String,
    /// NFC.
    pub name: String,
    /// NFC, at most 1024 characters.
    pub description: String,
    /// `None` for a top-level group.
    pub parent_id: Option<GroupId>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC.
    pub updated_at: PrimitiveDateTime,
    /// Whether members may ask to join it.
    pub accepts_join_requests: bool,
}

impl Entity for GroupEntity {}

/// `group` itself first, then each parent up to its top-level group. Empty
/// when the group doesn't exist; otherwise its length is the group's depth.
#[derive(Debug)]
pub struct GroupAncestors {
    pub group: GroupId,
}

impl Query for GroupAncestors {
    type Effect = Read<GroupEntity>;
}

impl Execute<PgSource> for GroupAncestors {
    type Output = Vec<GroupId>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let rows = sqlx::query_file!("sql/group_ancestors.sql", self.group as GroupId)
            .fetch_all(conn)
            .await?;
        Ok(rows.into_iter().map(|row| row.id).collect())
    }
}

/// A group and every group under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subtree {
    /// The group first, then its descendants.
    pub groups: Vec<GroupId>,
    /// Levels in the subtree: 1 for a group without children.
    pub height: usize,
}

/// The [`Subtree`] of `group`; `None` when the group doesn't exist.
#[derive(Debug)]
pub struct GroupSubtree {
    pub group: GroupId,
}

impl Query for GroupSubtree {
    type Effect = Read<GroupEntity>;
}

impl Execute<PgSource> for GroupSubtree {
    type Output = Option<Subtree>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let rows = sqlx::query_file!("sql/group_subtree.sql", self.group as GroupId)
            .fetch_all(conn)
            .await?;
        let height = rows.iter().map(|row| row.depth).max();
        Ok(height.map(|height| Subtree {
            groups: rows.into_iter().map(|row| row.id).collect(),
            height: usize::try_from(height).unwrap_or(usize::MAX),
        }))
    }
}

/// Every subject with a direct membership in `group` or a group under it,
/// whatever the membership's window, each once.
#[derive(Debug)]
pub struct SubjectsInSubtree {
    pub group: GroupId,
}

impl Query for SubjectsInSubtree {
    type Effect = (Read<GroupEntity>, Read<GroupMembershipEntity>);
}

impl Execute<PgSource> for SubjectsInSubtree {
    type Output = Vec<SubjectId>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let rows = sqlx::query_file!("sql/subjects_in_subtree.sql", self.group as GroupId)
            .fetch_all(conn)
            .await?;
        Ok(rows.into_iter().map(|row| row.subject_id).collect())
    }
}

/// Insert a group. A taken slug is a unique violation.
#[derive(Debug)]
pub struct InsertGroup {
    pub id: GroupId,
    pub slug: String,
    pub name: String,
    pub description: String,
    pub parent: Option<GroupId>,
}

impl Query for InsertGroup {
    type Effect = Write<GroupEntity>;
}

impl Execute<PgSource> for InsertGroup {
    type Output = GroupEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            GroupEntity,
            r#"INSERT INTO "membership"."group" ("id", "slug", "name", "description", "parent_id")
            VALUES ($1, $2, $3, $4, $5)
            RETURNING "id" AS "id: GroupId", "slug", "name", "description",
                "parent_id" AS "parent_id: GroupId", "created_at", "updated_at",
                "accepts_join_requests""#,
            self.id as GroupId,
            self.slug,
            self.name,
            self.description,
            self.parent.map(|parent| parent.0),
        )
        .fetch_one(conn)
        .await
    }
}

/// The group `group`, if it exists.
#[derive(Debug)]
pub struct FindGroup {
    pub group: GroupId,
}

impl Query for FindGroup {
    type Effect = Read<GroupEntity>;
}

impl Execute<PgSource> for FindGroup {
    type Output = Option<GroupEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            GroupEntity,
            r#"SELECT "id" AS "id: GroupId", "slug", "name", "description",
                "parent_id" AS "parent_id: GroupId", "created_at", "updated_at",
                "accepts_join_requests"
            FROM "membership"."group" WHERE "id" = $1"#,
            self.group as GroupId,
        )
        .fetch_optional(conn)
        .await
    }
}

/// A group's ID with its slug.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupSlug {
    pub id: GroupId,
    pub slug: String,
}

/// The slugs of those of `groups` that exist, by slug.
#[derive(Debug)]
pub struct GroupSlugs {
    pub groups: Vec<GroupId>,
}

impl Query for GroupSlugs {
    type Effect = Read<GroupEntity>;
}

impl Execute<PgSource> for GroupSlugs {
    type Output = Vec<GroupSlug>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let groups: Vec<Uuid> = self.groups.into_iter().map(|id| id.0).collect();
        sqlx::query_as!(
            GroupSlug,
            r#"SELECT "id" AS "id: GroupId", "slug" FROM "membership"."group"
            WHERE "id" = ANY($1) ORDER BY "slug""#,
            &groups[..],
        )
        .fetch_all(conn)
        .await
    }
}

/// Change the fields of `group` that are set; `None` if the group doesn't
/// exist. A taken slug is a unique violation.
#[derive(Debug)]
pub struct UpdateGroupProfile {
    pub group: GroupId,
    pub slug: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub accepts_join_requests: Option<bool>,
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for UpdateGroupProfile {
    type Effect = Write<GroupEntity>;
}

impl Execute<PgSource> for UpdateGroupProfile {
    type Output = Option<GroupEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            GroupEntity,
            "sql/update_group_profile.sql",
            self.group as GroupId,
            self.slug,
            self.name,
            self.description,
            self.accepts_join_requests,
            self.now,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Move `group` under `parent` (top level when `None`); `None` if the group
/// doesn't exist. Run it only under the group tree lock, after checking
/// for cycles and depth.
#[derive(Debug)]
pub struct SetGroupParent {
    pub group: GroupId,
    pub parent: Option<GroupId>,
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for SetGroupParent {
    type Effect = Write<GroupEntity>;
}

impl Execute<PgSource> for SetGroupParent {
    type Output = Option<GroupEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            GroupEntity,
            r#"UPDATE "membership"."group" SET "parent_id" = $2, "updated_at" = $3 WHERE "id" = $1
            RETURNING "id" AS "id: GroupId", "slug", "name", "description",
                "parent_id" AS "parent_id: GroupId", "created_at", "updated_at",
                "accepts_join_requests""#,
            self.group as GroupId,
            self.parent.map(|parent| parent.0),
            self.now,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Delete `group` with its memberships, the grants on it, its public
/// invitations, its join requests and the access rules' rows naming it;
/// `false` if it doesn't exist. A group with child groups is a foreign key
/// violation.
#[derive(Debug)]
pub struct DeleteGroupById {
    pub group: GroupId,
}

impl Query for DeleteGroupById {
    type Effect = (
        Write<GroupEntity>,
        Write<GroupMembershipEntity>,
        Write<GroupRoleGrantEntity>,
        Write<OrganizationRoleGrantEntity>,
        Write<InvitationEntity>,
        Write<InvitationTreeEntity>,
        Write<AccessRuleGroupEntity>,
        Write<JoinRequestEntity>,
    );
}

impl Execute<PgSource> for DeleteGroupById {
    type Output = bool;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"DELETE FROM "membership"."group" WHERE "id" = $1"#,
            self.group as GroupId,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected() > 0)
    }
}

/// A page of the children of `parent` (the top-level groups when `None`),
/// newest first: those with an ID below `before` (all when `None`).
#[derive(Debug)]
pub struct ListGroupsPage {
    pub parent: Option<GroupId>,
    pub before: Option<GroupId>,
    pub limit: i64,
}

impl Query for ListGroupsPage {
    type Effect = Read<GroupEntity>;
}

impl Execute<PgSource> for ListGroupsPage {
    type Output = Vec<GroupEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            GroupEntity,
            "sql/list_groups_page.sql",
            self.parent.map(|parent| parent.0),
            self.before.map(|before| before.0),
            self.limit,
        )
        .fetch_all(conn)
        .await
    }
}

/// A page of the groups that accept join requests, newest first: those with
/// an ID below `before` (all when `None`).
#[derive(Debug)]
pub struct ListJoinableGroupsPage {
    pub before: Option<GroupId>,
    pub limit: i64,
}

impl Query for ListJoinableGroupsPage {
    type Effect = Read<GroupEntity>;
}

impl Execute<PgSource> for ListJoinableGroupsPage {
    type Output = Vec<GroupEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            GroupEntity,
            "sql/list_joinable_groups_page.sql",
            self.before.map(|before| before.0),
            self.limit,
        )
        .fetch_all(conn)
        .await
    }
}

/// Every permission of the organization roles granted on `group` or a group
/// above it whose grant hasn't ended at `now`, including grants that start
/// later, each once.
#[derive(Debug)]
pub struct OrganizationPermissionsAboveGroup {
    pub group: GroupId,
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for OrganizationPermissionsAboveGroup {
    type Effect = (
        Read<GroupEntity>,
        Read<OrganizationRoleGrantEntity>,
        Read<RolePermissionEntity>,
    );
}

impl Execute<PgSource> for OrganizationPermissionsAboveGroup {
    type Output = Vec<String>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let rows = sqlx::query_file!(
            "sql/organization_permissions_above_group.sql",
            self.group as GroupId,
            self.now,
        )
        .fetch_all(conn)
        .await?;
        Ok(rows.into_iter().map(|row| row.permission_name).collect())
    }
}
