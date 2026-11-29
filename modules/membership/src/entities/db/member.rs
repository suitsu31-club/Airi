//! The `membership.member` table: the directory. A member is the user; every
//! other module keys its data by [`MemberId`].
//!
//! Members are tombstoned, never deleted: a `deleted` member keeps its row
//! (so foreign keys stay valid) with its personal data erased.

use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::postgres::{PgArgumentBuffer, PgTypeInfo, PgValueRef};
use sqlx::{Decode, Encode, Postgres, Type};
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::Entity;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct MemberId(pub Uuid);

impl MemberId {
    /// A fresh, time-ordered ID.
    pub fn generate() -> Self {
        Self(Uuid::now_v7())
    }
}

/// Whether a member is a person or a machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberKind {
    Human,
    /// A service account: its credentials live in `auth`; groups, roles and
    /// access rules apply to it as to a person. Never holds root.
    Service,
}

impl MemberKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Human => "human",
            Self::Service => "service",
        }
    }
}

impl Type<Postgres> for MemberKind {
    fn type_info() -> PgTypeInfo {
        <&str as Type<Postgres>>::type_info()
    }

    fn compatible(ty: &PgTypeInfo) -> bool {
        <&str as Type<Postgres>>::compatible(ty)
    }
}

impl Encode<'_, Postgres> for MemberKind {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        <&str as Encode<Postgres>>::encode(self.as_str(), buf)
    }
}

impl<'r> Decode<'r, Postgres> for MemberKind {
    fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
        match <&str as Decode<Postgres>>::decode(value)? {
            "human" => Ok(Self::Human),
            "service" => Ok(Self::Service),
            other => Err(format!("unknown member kind {other:?}").into()),
        }
    }
}

/// Where a member is in its lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberState {
    /// Created by an invitation and not yet redeemed. Username and display
    /// name may still be unset.
    Invited,
    Active,
    Suspended,
    /// Tombstone: username, display name and locale are erased, and the
    /// username is free again. Final.
    Deleted,
}

impl MemberState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Invited => "invited",
            Self::Active => "active",
            Self::Suspended => "suspended",
            Self::Deleted => "deleted",
        }
    }
}

impl Type<Postgres> for MemberState {
    fn type_info() -> PgTypeInfo {
        <&str as Type<Postgres>>::type_info()
    }

    fn compatible(ty: &PgTypeInfo) -> bool {
        <&str as Type<Postgres>>::compatible(ty)
    }
}

impl Encode<'_, Postgres> for MemberState {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        <&str as Encode<Postgres>>::encode(self.as_str(), buf)
    }
}

impl<'r> Decode<'r, Postgres> for MemberState {
    fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
        match <&str as Decode<Postgres>>::decode(value)? {
            "invited" => Ok(Self::Invited),
            "active" => Ok(Self::Active),
            "suspended" => Ok(Self::Suspended),
            "deleted" => Ok(Self::Deleted),
            other => Err(format!("unknown member state {other:?}").into()),
        }
    }
}

/// A row of `membership.member`.
///
/// `username` and `display_name` are set unless the member is
/// [`Invited`](MemberState::Invited) or [`Deleted`](MemberState::Deleted);
/// a deleted member has no username, display name or locale.
#[derive(Debug, Clone)]
pub struct MemberEntity {
    pub id: MemberId,
    pub kind: MemberKind,
    pub state: MemberState,
    /// Unique; the `/u/{username}` path segment: lowercase ASCII letters and
    /// digits, single hyphens between them, 1–39 characters.
    pub username: Option<String>,
    /// Free text, not unique, NFC.
    pub display_name: Option<String>,
    /// BCP 47 tag; `None` uses the site default.
    pub locale: Option<String>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC.
    pub updated_at: PrimitiveDateTime,
    /// UTC; set exactly when the member is deleted.
    pub deleted_at: Option<PrimitiveDateTime>,
}

impl Entity for MemberEntity {}
