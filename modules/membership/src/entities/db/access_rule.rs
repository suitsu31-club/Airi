//! The `membership.access_rule`, `membership.access_rule_group` and
//! `membership.access_rule_role` tables: who may use a resource another
//! module owns.
//!
//! A rule admits its resource's owner, and whoever its rows name: the
//! members of a group (or of a group under it), the holders of a role, or
//! every active member. Windows of memberships and grants are honoured as
//! for permissions.

use crate::entities::db::group::{GroupEntity, GroupId};
use crate::entities::db::role::{RoleEntity, RoleId};
use crate::entities::db::subject::{SubjectId, SubjectKind, subject_id, subject_kind};
use sqlx::PgConnection;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// A resource another module owns, as access rules name it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ResourceKey {
    /// Named by the owning module, e.g. `connection.application`:
    /// dot-separated segments of lowercase ASCII letters, digits and
    /// underscores, each starting with a letter, at most 128 characters.
    pub kind: String,
    /// The resource's ID in the owning module.
    pub id: Uuid,
}

/// A row of `membership.access_rule`, keyed by `(resource_kind,
/// resource_id)`.
///
/// `owner_id` and `owner_kind` are both set or both `None`; purging the
/// owner sets both to `None`.
#[derive(Debug, Clone)]
pub struct AccessRuleEntity {
    pub resource_kind: String,
    pub resource_id: Uuid,
    pub owner_id: Option<SubjectId>,
    pub owner_kind: Option<SubjectKind>,
    /// Whether every active member is admitted.
    pub everyone: bool,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC.
    pub updated_at: PrimitiveDateTime,
}

impl Entity for AccessRuleEntity {}

/// A row of `membership.access_rule_group`: the rule admits the members of
/// `group_id` and of every group under it.
#[derive(Debug, Clone)]
pub struct AccessRuleGroupEntity {
    pub resource_kind: String,
    pub resource_id: Uuid,
    pub group_id: GroupId,
}

impl Entity for AccessRuleGroupEntity {}

/// A row of `membership.access_rule_role`: the rule admits the holders of
/// `role_id`.
#[derive(Debug, Clone)]
pub struct AccessRuleRoleEntity {
    pub resource_kind: String,
    pub resource_id: Uuid,
    pub role_id: RoleId,
}

impl Entity for AccessRuleRoleEntity {}

/// Create the rule of `resource`, admitting only `owner`. A rule that
/// exists is a unique violation, a malformed kind a check violation, and an
/// unknown owner a foreign key violation.
#[derive(Debug)]
pub struct InsertAccessRule {
    pub resource: ResourceKey,
    pub owner: Option<rebac::Subject>,
}

impl Query for InsertAccessRule {
    type Effect = Write<AccessRuleEntity>;
}

impl Execute<PgSource> for InsertAccessRule {
    type Output = AccessRuleEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            AccessRuleEntity,
            r#"INSERT INTO "membership"."access_rule"
                   ("resource_kind", "resource_id", "owner_id", "owner_kind")
               VALUES ($1, $2, $3, $4)
               RETURNING "resource_kind", "resource_id",
                   "owner_id" AS "owner_id: SubjectId",
                   "owner_kind" AS "owner_kind: SubjectKind",
                   "everyone", "created_at", "updated_at""#,
            self.resource.kind,
            self.resource.id,
            self.owner.map(subject_id) as Option<SubjectId>,
            self.owner.map(subject_kind) as Option<SubjectKind>,
        )
        .fetch_one(conn)
        .await
    }
}

/// The rule of `resource`; `None` if it has none.
#[derive(Debug)]
pub struct FindAccessRule {
    pub resource: ResourceKey,
}

impl Query for FindAccessRule {
    type Effect = Read<AccessRuleEntity>;
}

impl Execute<PgSource> for FindAccessRule {
    type Output = Option<AccessRuleEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            AccessRuleEntity,
            r#"SELECT "resource_kind", "resource_id",
                   "owner_id" AS "owner_id: SubjectId",
                   "owner_kind" AS "owner_kind: SubjectKind",
                   "everyone", "created_at", "updated_at"
               FROM "membership"."access_rule"
               WHERE "resource_kind" = $1 AND "resource_id" = $2"#,
            self.resource.kind,
            self.resource.id,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Set whether the rule of `resource` admits every active member, locking
/// it; `None` if it has none.
#[derive(Debug)]
pub struct SetAccessRuleEveryone {
    pub resource: ResourceKey,
    pub everyone: bool,
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for SetAccessRuleEveryone {
    type Effect = Write<AccessRuleEntity>;
}

impl Execute<PgSource> for SetAccessRuleEveryone {
    type Output = Option<AccessRuleEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            AccessRuleEntity,
            r#"UPDATE "membership"."access_rule" SET "everyone" = $3, "updated_at" = $4
               WHERE "resource_kind" = $1 AND "resource_id" = $2
               RETURNING "resource_kind", "resource_id",
                   "owner_id" AS "owner_id: SubjectId",
                   "owner_kind" AS "owner_kind: SubjectKind",
                   "everyone", "created_at", "updated_at""#,
            self.resource.kind,
            self.resource.id,
            self.everyone,
            self.now,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Delete the rule of `resource` with its groups and roles. Rows deleted:
/// `0` if it has none.
#[derive(Debug)]
pub struct DeleteAccessRule {
    pub resource: ResourceKey,
}

impl Query for DeleteAccessRule {
    type Effect = (
        Write<AccessRuleEntity>,
        Write<AccessRuleGroupEntity>,
        Write<AccessRuleRoleEntity>,
    );
}

impl Execute<PgSource> for DeleteAccessRule {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"DELETE FROM "membership"."access_rule"
               WHERE "resource_kind" = $1 AND "resource_id" = $2"#,
            self.resource.kind,
            self.resource.id,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// The groups the rule of `resource` admits, by ID.
#[derive(Debug)]
pub struct AccessRuleGroups {
    pub resource: ResourceKey,
}

impl Query for AccessRuleGroups {
    type Effect = Read<AccessRuleGroupEntity>;
}

impl Execute<PgSource> for AccessRuleGroups {
    type Output = Vec<GroupId>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_scalar!(
            r#"SELECT "group_id" AS "group_id: GroupId" FROM "membership"."access_rule_group"
               WHERE "resource_kind" = $1 AND "resource_id" = $2
               ORDER BY "group_id""#,
            self.resource.kind,
            self.resource.id,
        )
        .fetch_all(conn)
        .await
    }
}

/// The roles the rule of `resource` admits, by ID.
#[derive(Debug)]
pub struct AccessRuleRoles {
    pub resource: ResourceKey,
}

impl Query for AccessRuleRoles {
    type Effect = Read<AccessRuleRoleEntity>;
}

impl Execute<PgSource> for AccessRuleRoles {
    type Output = Vec<RoleId>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_scalar!(
            r#"SELECT "role_id" AS "role_id: RoleId" FROM "membership"."access_rule_role"
               WHERE "resource_kind" = $1 AND "resource_id" = $2
               ORDER BY "role_id""#,
            self.resource.kind,
            self.resource.id,
        )
        .fetch_all(conn)
        .await
    }
}

/// Remove every group from the rule of `resource`. Rows deleted.
#[derive(Debug)]
pub struct DeleteAccessRuleGroups {
    pub resource: ResourceKey,
}

impl Query for DeleteAccessRuleGroups {
    type Effect = Write<AccessRuleGroupEntity>;
}

impl Execute<PgSource> for DeleteAccessRuleGroups {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"DELETE FROM "membership"."access_rule_group"
               WHERE "resource_kind" = $1 AND "resource_id" = $2"#,
            self.resource.kind,
            self.resource.id,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// Remove every role from the rule of `resource`. Rows deleted.
#[derive(Debug)]
pub struct DeleteAccessRuleRoles {
    pub resource: ResourceKey,
}

impl Query for DeleteAccessRuleRoles {
    type Effect = Write<AccessRuleRoleEntity>;
}

impl Execute<PgSource> for DeleteAccessRuleRoles {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"DELETE FROM "membership"."access_rule_role"
               WHERE "resource_kind" = $1 AND "resource_id" = $2"#,
            self.resource.kind,
            self.resource.id,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// Add `groups` to the rule of `resource`. An unknown group or rule is a
/// foreign key violation, a group already there (or listed twice) a unique
/// violation. Rows inserted.
#[derive(Debug)]
pub struct InsertAccessRuleGroups {
    pub resource: ResourceKey,
    pub groups: Vec<GroupId>,
}

impl Query for InsertAccessRuleGroups {
    type Effect = (Write<AccessRuleGroupEntity>, Read<GroupEntity>);
}

impl Execute<PgSource> for InsertAccessRuleGroups {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let groups: Vec<Uuid> = self.groups.into_iter().map(|group| group.0).collect();
        let done = sqlx::query_file!(
            "sql/insert_access_rule_groups.sql",
            self.resource.kind,
            self.resource.id,
            &groups[..],
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// Add `roles` to the rule of `resource`. An unknown role or rule is a
/// foreign key violation, a role already there (or listed twice) a unique
/// violation. Rows inserted.
#[derive(Debug)]
pub struct InsertAccessRuleRoles {
    pub resource: ResourceKey,
    pub roles: Vec<RoleId>,
}

impl Query for InsertAccessRuleRoles {
    type Effect = (Write<AccessRuleRoleEntity>, Read<RoleEntity>);
}

impl Execute<PgSource> for InsertAccessRuleRoles {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let roles: Vec<Uuid> = self.roles.into_iter().map(|role| role.0).collect();
        let done = sqlx::query_file!(
            "sql/insert_access_rule_roles.sql",
            self.resource.kind,
            self.resource.id,
            &roles[..],
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}
