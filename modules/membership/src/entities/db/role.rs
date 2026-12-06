//! The `membership.role` and `membership.role_permission` tables: a role is a
//! named set of permissions of one scope.

use crate::entities::db::access_rule::AccessRuleRoleEntity;
use crate::entities::db::grant::{GroupRoleGrantEntity, OrganizationRoleGrantEntity};
use crate::entities::db::group::GroupEntity;
use crate::entities::db::group_membership::GroupMembershipEntity;
use crate::entities::db::permission::{PermissionName, Scope};
use crate::entities::db::subject::SubjectId;
use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::postgres::{PgArgumentBuffer, PgTypeInfo, PgValueRef};
use sqlx::{Decode, Encode, PgConnection, Postgres, Type};
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct RoleId(pub Uuid);

impl RoleId {
    /// The built-in [`Root`](RoleKind::Root) role.
    pub const ROOT: Self = Self(Uuid::from_u128(0x0000_0000_0000_7000_8000_0000_0000_0001));
    /// The built-in [`IdentityAdmin`](RoleKind::IdentityAdmin) role.
    pub const IDENTITY_ADMIN: Self =
        Self(Uuid::from_u128(0x0000_0000_0000_7000_8000_0000_0000_0002));
    /// The built-in [`GroupMaintainer`](RoleKind::GroupMaintainer) role.
    pub const GROUP_MAINTAINER: Self =
        Self(Uuid::from_u128(0x0000_0000_0000_7000_8000_0000_0000_0003));
    /// The built-in [`Secret`](RoleKind::Secret) role.
    pub const SECRET: Self = Self(Uuid::from_u128(0x0000_0000_0000_7000_8000_0000_0000_0004));

    /// A fresh, time-ordered ID for a custom role. Built-in roles have the
    /// fixed IDs above.
    pub fn generate() -> Self {
        Self(Uuid::now_v7())
    }
}

/// A built-in role, or a custom one. Each built-in kind exists exactly once;
/// built-in roles can't be renamed, deleted, or have their permissions
/// edited at run time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleKind {
    /// Organization-scoped; allows every check. Granted only to human
    /// members, without a validity window, and only by root.
    Root,
    /// Organization-scoped; allows every read check and nothing else. Same
    /// holder rules as root.
    Secret,
    /// Organization-scoped; manages members, groups, roles and grants. Its
    /// permissions are declared in code.
    IdentityAdmin,
    /// Group-scoped; manages a group and every group under it. Its
    /// permissions are declared in code.
    GroupMaintainer,
    /// Created at run time, of either scope.
    Custom,
}

impl RoleKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Root => "root",
            Self::Secret => "secret",
            Self::IdentityAdmin => "identity_admin",
            Self::GroupMaintainer => "group_maintainer",
            Self::Custom => "custom",
        }
    }
}

impl Type<Postgres> for RoleKind {
    fn type_info() -> PgTypeInfo {
        <&str as Type<Postgres>>::type_info()
    }

    fn compatible(ty: &PgTypeInfo) -> bool {
        <&str as Type<Postgres>>::compatible(ty)
    }
}

impl Encode<'_, Postgres> for RoleKind {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        <&str as Encode<Postgres>>::encode(self.as_str(), buf)
    }
}

impl<'r> Decode<'r, Postgres> for RoleKind {
    fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
        match <&str as Decode<Postgres>>::decode(value)? {
            "root" => Ok(Self::Root),
            "secret" => Ok(Self::Secret),
            "identity_admin" => Ok(Self::IdentityAdmin),
            "group_maintainer" => Ok(Self::GroupMaintainer),
            "custom" => Ok(Self::Custom),
            other => Err(format!("unknown role kind {other:?}").into()),
        }
    }
}

/// A row of `membership.role`.
#[derive(Debug, Clone)]
pub struct RoleEntity {
    pub id: RoleId,
    pub kind: RoleKind,
    pub scope: Scope,
    /// Unique, 1–128 characters.
    pub name: String,
    pub description: String,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC.
    pub updated_at: PrimitiveDateTime,
}

impl Entity for RoleEntity {}

/// A row of `membership.role_permission`, keyed by
/// `(role_id, permission_name)`. `scope` is the scope of both the role and
/// the permission: a role holds only permissions of its own scope.
/// `role_kind` is never root or secret: they hold no permissions.
#[derive(Debug, Clone)]
pub struct RolePermissionEntity {
    pub role_id: RoleId,
    pub permission_name: PermissionName,
    pub scope: Scope,
    /// The kind of `role_id`, kept here so the database can exclude root and
    /// secret.
    pub role_kind: RoleKind,
}

impl Entity for RolePermissionEntity {}

/// Every subject whose permissions `role` reaches, each once, whatever the
/// windows: its direct organization grantees, the members of the subtrees
/// of the groups it is granted to, and its group-role grantees.
#[derive(Debug)]
pub struct RoleHolders {
    pub role: RoleId,
}

impl Query for RoleHolders {
    type Effect = (
        Read<OrganizationRoleGrantEntity>,
        Read<GroupRoleGrantEntity>,
        Read<GroupMembershipEntity>,
        Read<GroupEntity>,
    );
}

impl Execute<PgSource> for RoleHolders {
    type Output = Vec<SubjectId>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let rows = sqlx::query_file!("sql/role_holders.sql", self.role as RoleId)
            .fetch_all(conn)
            .await?;
        Ok(rows.into_iter().map(|row| row.subject_id).collect())
    }
}

/// The role `role`.
#[derive(Debug)]
pub struct FindRole {
    pub role: RoleId,
}

impl Query for FindRole {
    type Effect = Read<RoleEntity>;
}

impl Execute<PgSource> for FindRole {
    type Output = Option<RoleEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            RoleEntity,
            r#"SELECT "id" AS "id: RoleId", "kind" AS "kind: RoleKind", "scope" AS "scope: Scope",
                   "name", "description", "created_at", "updated_at"
               FROM "membership"."role" WHERE "id" = $1"#,
            self.role as RoleId,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Every role, by name.
#[derive(Debug)]
pub struct ListRoles;

impl Query for ListRoles {
    type Effect = Read<RoleEntity>;
}

impl Execute<PgSource> for ListRoles {
    type Output = Vec<RoleEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            RoleEntity,
            r#"SELECT "id" AS "id: RoleId", "kind" AS "kind: RoleKind", "scope" AS "scope: Scope",
                   "name", "description", "created_at", "updated_at"
               FROM "membership"."role" ORDER BY "name""#,
        )
        .fetch_all(conn)
        .await
    }
}

/// Which of `roles` exist.
#[derive(Debug)]
pub struct ExistingRoles {
    pub roles: Vec<RoleId>,
}

impl Query for ExistingRoles {
    type Effect = Read<RoleEntity>;
}

impl Execute<PgSource> for ExistingRoles {
    type Output = Vec<RoleId>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let roles: Vec<Uuid> = self.roles.into_iter().map(|id| id.0).collect();
        sqlx::query_scalar!(
            r#"SELECT "id" AS "id: RoleId" FROM "membership"."role" WHERE "id" = ANY($1)"#,
            &roles[..],
        )
        .fetch_all(conn)
        .await
    }
}

/// The names of those of `roles` that exist, sorted.
#[derive(Debug)]
pub struct RoleNames {
    pub roles: Vec<RoleId>,
}

impl Query for RoleNames {
    type Effect = Read<RoleEntity>;
}

impl Execute<PgSource> for RoleNames {
    type Output = Vec<String>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let roles: Vec<Uuid> = self.roles.into_iter().map(|id| id.0).collect();
        sqlx::query_scalar!(
            r#"SELECT "name" FROM "membership"."role" WHERE "id" = ANY($1) ORDER BY "name""#,
            &roles[..],
        )
        .fetch_all(conn)
        .await
    }
}

/// Every row of `membership.role_permission`.
#[derive(Debug)]
pub struct AllRolePermissions;

impl Query for AllRolePermissions {
    type Effect = Read<RolePermissionEntity>;
}

impl Execute<PgSource> for AllRolePermissions {
    type Output = Vec<RolePermissionEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            RolePermissionEntity,
            r#"SELECT "role_id" AS "role_id: RoleId",
                   "permission_name" AS "permission_name: PermissionName",
                   "scope" AS "scope: Scope", "role_kind" AS "role_kind: RoleKind"
               FROM "membership"."role_permission""#,
        )
        .fetch_all(conn)
        .await
    }
}

/// The permission names `role` holds, sorted.
#[derive(Debug)]
pub struct PermissionsOfRole {
    pub role: RoleId,
}

impl Query for PermissionsOfRole {
    type Effect = Read<RolePermissionEntity>;
}

impl Execute<PgSource> for PermissionsOfRole {
    type Output = Vec<PermissionName>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let rows = sqlx::query!(
            r#"SELECT "permission_name" AS "permission_name: PermissionName"
               FROM "membership"."role_permission" WHERE "role_id" = $1
               ORDER BY "permission_name""#,
            self.role as RoleId,
        )
        .fetch_all(conn)
        .await?;
        Ok(rows.into_iter().map(|row| row.permission_name).collect())
    }
}

/// Create a [`Custom`](RoleKind::Custom) role. Fails with a unique
/// violation when the name is taken.
#[derive(Debug)]
pub struct InsertCustomRole {
    pub id: RoleId,
    pub scope: Scope,
    pub name: String,
    pub description: String,
}

impl Query for InsertCustomRole {
    type Effect = Write<RoleEntity>;
}

impl Execute<PgSource> for InsertCustomRole {
    type Output = RoleEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            RoleEntity,
            r#"INSERT INTO "membership"."role" ("id", "kind", "scope", "name", "description")
               VALUES ($1, 'custom', $2, $3, $4)
               RETURNING "id" AS "id: RoleId", "kind" AS "kind: RoleKind",
                   "scope" AS "scope: Scope", "name", "description", "created_at", "updated_at""#,
            self.id as RoleId,
            self.scope as Scope,
            self.name,
            self.description,
        )
        .fetch_one(conn)
        .await
    }
}

/// Rename and describe the custom role `role`; `None` when there is no such
/// custom role. Fails with a unique violation when the name is taken.
#[derive(Debug)]
pub struct UpdateCustomRole {
    pub role: RoleId,
    pub name: String,
    pub description: String,
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for UpdateCustomRole {
    type Effect = Write<RoleEntity>;
}

impl Execute<PgSource> for UpdateCustomRole {
    type Output = Option<RoleEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            RoleEntity,
            r#"UPDATE "membership"."role" SET "name" = $2, "description" = $3, "updated_at" = $4
               WHERE "id" = $1 AND "kind" = 'custom'
               RETURNING "id" AS "id: RoleId", "kind" AS "kind: RoleKind",
                   "scope" AS "scope: Scope", "name", "description", "created_at", "updated_at""#,
            self.role as RoleId,
            self.name,
            self.description,
            self.now,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Delete the custom role `role`; its permissions, grants and the access
/// rules' rows naming it cascade. Rows deleted.
#[derive(Debug)]
pub struct DeleteCustomRole {
    pub role: RoleId,
}

impl Query for DeleteCustomRole {
    type Effect = (
        Write<RoleEntity>,
        Write<RolePermissionEntity>,
        Write<OrganizationRoleGrantEntity>,
        Write<GroupRoleGrantEntity>,
        Write<AccessRuleRoleEntity>,
    );
}

impl Execute<PgSource> for DeleteCustomRole {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"DELETE FROM "membership"."role" WHERE "id" = $1 AND "kind" = 'custom'"#,
            self.role as RoleId,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// Remove every permission of `role`. Rows deleted.
#[derive(Debug)]
pub struct DeleteRolePermissions {
    pub role: RoleId,
}

impl Query for DeleteRolePermissions {
    type Effect = Write<RolePermissionEntity>;
}

impl Execute<PgSource> for DeleteRolePermissions {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"DELETE FROM "membership"."role_permission" WHERE "role_id" = $1"#,
            self.role as RoleId,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// Give `role` (of `scope` and `role_kind`) the permissions `names`. Fails
/// with a foreign key violation when a name is unknown or of another scope,
/// a unique violation when `role` already holds one or `names` lists one
/// twice, and a check violation for root or secret. Rows inserted.
#[derive(Debug)]
pub struct InsertRolePermissions {
    pub role: RoleId,
    pub scope: Scope,
    pub role_kind: RoleKind,
    pub names: Vec<String>,
}

impl Query for InsertRolePermissions {
    type Effect = Write<RolePermissionEntity>;
}

impl Execute<PgSource> for InsertRolePermissions {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query_file!(
            "sql/insert_role_permissions.sql",
            self.role as RoleId,
            self.scope as Scope,
            self.role_kind as RoleKind,
            &self.names,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}
