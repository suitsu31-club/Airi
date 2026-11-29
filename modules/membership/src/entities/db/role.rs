//! The `membership.role` and `membership.role_permission` tables: a role is a
//! named set of permissions of one scope.

use crate::entities::db::permission::{PermissionName, Scope};
use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::postgres::{PgArgumentBuffer, PgTypeInfo, PgValueRef};
use sqlx::{Decode, Encode, Postgres, Type};
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::Entity;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct RoleId(pub Uuid);

impl RoleId {
    /// A fresh, time-ordered ID for a custom role. Built-in roles have fixed
    /// IDs; look them up by [`RoleKind`].
    pub fn generate() -> Self {
        Self(Uuid::now_v7())
    }
}

/// A built-in role, or a custom one. Each built-in kind exists exactly once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleKind {
    /// Organization-scoped; allows every check. Granted only to human
    /// members, without a validity window.
    Root,
    /// Organization-scoped; manages members, groups, roles and grants.
    IdentityAdmin,
    /// Group-scoped; manages a group and every group under it.
    GroupMaintainer,
    /// Created at run time, of either scope.
    Custom,
}

impl RoleKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Root => "root",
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
#[derive(Debug, Clone)]
pub struct RolePermissionEntity {
    pub role_id: RoleId,
    pub permission_name: PermissionName,
    pub scope: Scope,
}

impl Entity for RolePermissionEntity {}
