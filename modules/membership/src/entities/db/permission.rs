//! The `membership.permission` table: permission names, declared in code by
//! the module that checks them and synced here by `manage-tool`.

use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::postgres::{PgArgumentBuffer, PgTypeInfo, PgValueRef};
use sqlx::{Decode, Encode, Postgres, Type};
use wakuwaku::entity::Entity;

/// Dot-separated lowercase segments, e.g. `membership.change_username`; at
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

/// A row of `membership.permission`.
#[derive(Debug, Clone)]
pub struct PermissionEntity {
    pub name: PermissionName,
    pub scope: Scope,
    pub description: String,
}

impl Entity for PermissionEntity {}
