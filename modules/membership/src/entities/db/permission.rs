//! The `membership.permission` table: permission names, declared in code by
//! the module that checks them and synced here by `manage-tool`.

use crate::entities::db::role::RolePermissionEntity;
use crate::entities::db::subject::{SubjectEntity, SubjectId};
use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::postgres::{PgArgumentBuffer, PgTypeInfo, PgValueRef};
use sqlx::{Decode, Encode, PgConnection, Postgres, Type};
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// Dot-separated lowercase segments, e.g. `membership.members.read`; at
/// most 128 characters.
#[derive(Debug, Clone, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct PermissionName(pub String);

/// What a permission or a role applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Everywhere.
    Organization,
    /// One group and every group under it.
    Group,
}

impl Scope {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Organization => "organization",
            Self::Group => "group",
        }
    }
}

impl From<rebac::Scope> for Scope {
    fn from(value: rebac::Scope) -> Self {
        match value {
            rebac::Scope::Organization => Self::Organization,
            rebac::Scope::Group => Self::Group,
        }
    }
}

impl From<Scope> for rebac::Scope {
    fn from(value: Scope) -> Self {
        match value {
            Scope::Organization => Self::Organization,
            Scope::Group => Self::Group,
        }
    }
}

impl Type<Postgres> for Scope {
    fn type_info() -> PgTypeInfo {
        <&str as Type<Postgres>>::type_info()
    }

    fn compatible(ty: &PgTypeInfo) -> bool {
        <&str as Type<Postgres>>::compatible(ty)
    }
}

impl Encode<'_, Postgres> for Scope {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        <&str as Encode<Postgres>>::encode(self.as_str(), buf)
    }
}

impl<'r> Decode<'r, Postgres> for Scope {
    fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
        match <&str as Decode<Postgres>>::decode(value)? {
            "organization" => Ok(Self::Organization),
            "group" => Ok(Self::Group),
            other => Err(format!("unknown scope {other:?}").into()),
        }
    }
}

/// Whether a permission only reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Allowed to the secret role.
    Read,
    Write,
}

impl Access {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
        }
    }
}

impl From<rebac::Access> for Access {
    fn from(value: rebac::Access) -> Self {
        match value {
            rebac::Access::Read => Self::Read,
            rebac::Access::Write => Self::Write,
        }
    }
}

impl From<Access> for rebac::Access {
    fn from(value: Access) -> Self {
        match value {
            Access::Read => Self::Read,
            Access::Write => Self::Write,
        }
    }
}

impl Type<Postgres> for Access {
    fn type_info() -> PgTypeInfo {
        <&str as Type<Postgres>>::type_info()
    }

    fn compatible(ty: &PgTypeInfo) -> bool {
        <&str as Type<Postgres>>::compatible(ty)
    }
}

impl Encode<'_, Postgres> for Access {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        <&str as Encode<Postgres>>::encode(self.as_str(), buf)
    }
}

impl<'r> Decode<'r, Postgres> for Access {
    fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
        match <&str as Decode<Postgres>>::decode(value)? {
            "read" => Ok(Self::Read),
            "write" => Ok(Self::Write),
            other => Err(format!("unknown permission access {other:?}").into()),
        }
    }
}

/// A row of `membership.permission`.
#[derive(Debug, Clone)]
pub struct PermissionEntity {
    pub name: PermissionName,
    pub scope: Scope,
    pub access: Access,
    pub description: String,
}

impl Entity for PermissionEntity {}

/// Every permission, by name.
#[derive(Debug)]
pub struct ListPermissions;

impl Query for ListPermissions {
    type Effect = Read<PermissionEntity>;
}

impl Execute<PgSource> for ListPermissions {
    type Output = Vec<PermissionEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            PermissionEntity,
            r#"SELECT "name" AS "name: PermissionName", "scope" AS "scope: Scope",
                   "access" AS "access: Access", "description"
               FROM "membership"."permission" ORDER BY "name""#,
        )
        .fetch_all(conn)
        .await
    }
}

/// Insert each permission, or overwrite the one with its name. The four
/// lists are parallel. Rows written.
///
/// A permission whose scope changes must lose its role permissions first
/// ([`DeleteRescopedRolePermissions`]): they pin the old scope.
#[derive(Debug)]
pub struct UpsertPermissions {
    pub names: Vec<String>,
    pub scopes: Vec<String>,
    pub accesses: Vec<String>,
    pub descriptions: Vec<String>,
}

impl Query for UpsertPermissions {
    type Effect = Write<PermissionEntity>;
}

impl Execute<PgSource> for UpsertPermissions {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query_file!(
            "sql/upsert_permissions.sql",
            &self.names,
            &self.scopes,
            &self.accesses,
            &self.descriptions,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// Remove the role permissions of every listed permission whose stored
/// scope differs from the listed one (`names` and `scopes` are parallel).
/// Rows deleted.
#[derive(Debug)]
pub struct DeleteRescopedRolePermissions {
    pub names: Vec<String>,
    pub scopes: Vec<String>,
}

impl Query for DeleteRescopedRolePermissions {
    type Effect = Write<RolePermissionEntity>;
}

impl Execute<PgSource> for DeleteRescopedRolePermissions {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query_file!(
            "sql/delete_rescoped_role_permissions.sql",
            &self.names,
            &self.scopes,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// Delete every permission not in `keep`; their role permissions cascade.
/// Rows deleted.
#[derive(Debug)]
pub struct DeletePermissionsExcept {
    pub keep: Vec<String>,
}

impl Query for DeletePermissionsExcept {
    type Effect = (Write<PermissionEntity>, Write<RolePermissionEntity>);
}

impl Execute<PgSource> for DeletePermissionsExcept {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"DELETE FROM "membership"."permission" WHERE "name" <> ALL($1)"#,
            &self.keep,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// Every subject: what a permission sync may change.
#[derive(Debug)]
pub struct AllSubjectIds;

impl Query for AllSubjectIds {
    type Effect = Read<SubjectEntity>;
}

impl Execute<PgSource> for AllSubjectIds {
    type Output = Vec<SubjectId>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let rows = sqlx::query!(r#"SELECT "id" AS "id: SubjectId" FROM "membership"."subject""#)
            .fetch_all(conn)
            .await?;
        Ok(rows.into_iter().map(|row| row.id).collect())
    }
}
