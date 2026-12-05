//! The `membership.member` table: the directory of people. A member is a
//! [subject](crate::entities::db::subject); other modules key their data by
//! [`MemberId`].
//!
//! A deleted member is a restorable tombstone that keeps its personal data
//! until the purge job deletes the row (through its subject). Other modules
//! reference it with `ON DELETE SET NULL` for artifacts the member produced,
//! `ON DELETE CASCADE` for the member's personal data.

use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::postgres::{PgArgumentBuffer, PgTypeInfo, PgValueRef};
use sqlx::{Decode, Encode, PgConnection, Postgres, Type};
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

use crate::entities::db::contact_address::ContactAddressEntity;
use crate::entities::db::grant::OrganizationRoleGrantEntity;

/// The member's ID; also its [`SubjectId`](crate::entities::db::subject::SubjectId).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct MemberId(pub Uuid);

impl MemberId {
    /// A fresh, time-ordered ID.
    pub fn generate() -> Self {
        Self(Uuid::now_v7())
    }
}

/// Where a member is in its lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberState {
    /// Created by an invitation and not yet redeemed. Username and display
    /// name may still be unset. Denied every check, like a suspended
    /// member; revoking the invitation deletes the row.
    Invited,
    Active,
    /// Denied every check; can be reinstated.
    Suspended,
    /// Restorable tombstone: keeps its personal data, memberships and
    /// grants, is denied every check, and is purged after the configured
    /// delay.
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
/// [`Invited`](MemberState::Invited); `deleted_at` is set exactly when it is
/// [`Deleted`](MemberState::Deleted).
#[derive(Debug, Clone)]
pub struct MemberEntity {
    pub id: MemberId,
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

/// `text` escaped for a `LIKE … ESCAPE '\'` pattern: `%`, `_` and `\` match
/// themselves.
pub fn escape_like(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '%' | '_' | '\\') {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

/// A page of members, newest first: those with an ID below `before` (all
/// when `None`), optionally in `state`, and optionally whose username starts
/// with `query` or whose display name contains it, ignoring case.
#[derive(Debug)]
pub struct ListMembers {
    pub before: Option<MemberId>,
    pub state: Option<MemberState>,
    pub query: Option<String>,
    pub limit: i64,
}

impl Query for ListMembers {
    type Effect = Read<MemberEntity>;
}

impl Execute<PgSource> for ListMembers {
    type Output = Vec<MemberEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            MemberEntity,
            "sql/list_members.sql",
            self.before as Option<MemberId>,
            self.state as Option<MemberState>,
            self.query.as_deref().map(escape_like),
            self.limit,
        )
        .fetch_all(conn)
        .await
    }
}

/// Add a member. Its [subject](crate::entities::db::subject::InsertSubject)
/// must exist. Fails with a unique violation if `username` is taken.
#[derive(Debug)]
pub struct InsertMember {
    pub id: MemberId,
    pub state: MemberState,
    pub username: Option<String>,
    pub display_name: Option<String>,
    pub locale: Option<String>,
}

impl Query for InsertMember {
    type Effect = Write<MemberEntity>;
}

impl Execute<PgSource> for InsertMember {
    type Output = MemberEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            MemberEntity,
            r#"
            INSERT INTO "membership"."member" ("id", "state", "username", "display_name", "locale")
            VALUES ($1, $2, $3, $4, $5)
            RETURNING
                "id" AS "id: MemberId", "state" AS "state: MemberState", "username",
                "display_name", "locale", "created_at", "updated_at", "deleted_at"
            "#,
            self.id as MemberId,
            self.state as MemberState,
            self.username,
            self.display_name,
            self.locale,
        )
        .fetch_one(conn)
        .await
    }
}

/// One member, `None` if it doesn't exist.
#[derive(Debug, Clone, Copy)]
pub struct FindMember {
    pub id: MemberId,
}

impl Query for FindMember {
    type Effect = Read<MemberEntity>;
}

impl Execute<PgSource> for FindMember {
    type Output = Option<MemberEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            MemberEntity,
            r#"
            SELECT
                "id" AS "id: MemberId", "state" AS "state: MemberState", "username",
                "display_name", "locale", "created_at", "updated_at", "deleted_at"
            FROM "membership"."member"
            WHERE "id" = $1
            "#,
            self.id as MemberId,
        )
        .fetch_optional(conn)
        .await
    }
}

/// One member, locked until the transaction ends (`FOR UPDATE`); `None` if
/// it doesn't exist. Run it inside a transaction flow before changing the
/// member's state.
#[derive(Debug, Clone, Copy)]
pub struct LockMember {
    pub id: MemberId,
}

impl Query for LockMember {
    type Effect = Write<MemberEntity>;
}

impl Execute<PgSource> for LockMember {
    type Output = Option<MemberEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            MemberEntity,
            r#"
            SELECT
                "id" AS "id: MemberId", "state" AS "state: MemberState", "username",
                "display_name", "locale", "created_at", "updated_at", "deleted_at"
            FROM "membership"."member"
            WHERE "id" = $1
            FOR UPDATE
            "#,
            self.id as MemberId,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Move an existing member to `state`, with `deleted_at` (set exactly when
/// `state` is [`Deleted`](MemberState::Deleted)), at `at` (UTC).
#[derive(Debug, Clone, Copy)]
pub struct SetMemberState {
    pub id: MemberId,
    pub state: MemberState,
    pub deleted_at: Option<PrimitiveDateTime>,
    pub at: PrimitiveDateTime,
}

impl Query for SetMemberState {
    type Effect = Write<MemberEntity>;
}

impl Execute<PgSource> for SetMemberState {
    type Output = MemberEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            MemberEntity,
            r#"
            UPDATE "membership"."member"
            SET "state" = $2, "deleted_at" = $3, "updated_at" = $4
            WHERE "id" = $1
            RETURNING
                "id" AS "id: MemberId", "state" AS "state: MemberState", "username",
                "display_name", "locale", "created_at", "updated_at", "deleted_at"
            "#,
            self.id as MemberId,
            self.state as MemberState,
            self.deleted_at,
            self.at,
        )
        .fetch_one(conn)
        .await
    }
}

/// Make an `invited` member `active` with its names, at `at` (UTC). `None`
/// if no invited member has that ID; a unique violation if `username` is
/// taken.
#[derive(Debug)]
pub struct ActivateInvitedMember {
    pub id: MemberId,
    pub username: String,
    pub display_name: String,
    pub at: PrimitiveDateTime,
}

impl Query for ActivateInvitedMember {
    type Effect = Write<MemberEntity>;
}

impl Execute<PgSource> for ActivateInvitedMember {
    type Output = Option<MemberEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            MemberEntity,
            r#"
            UPDATE "membership"."member"
            SET "state" = 'active', "username" = $2, "display_name" = $3, "updated_at" = $4
            WHERE "id" = $1 AND "state" = 'invited'
            RETURNING
                "id" AS "id: MemberId", "state" AS "state: MemberState", "username",
                "display_name", "locale", "created_at", "updated_at", "deleted_at"
            "#,
            self.id as MemberId,
            self.username,
            self.display_name,
            self.at,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Change the profile of a member that isn't deleted, at `at` (UTC):
/// `display_name` when set, `locale` when `set_locale` (to `locale`, `None`
/// for the site default). `None` if no such member exists or it is deleted.
#[derive(Debug)]
pub struct SetMemberProfile {
    pub id: MemberId,
    pub display_name: Option<String>,
    pub set_locale: bool,
    pub locale: Option<String>,
    pub at: PrimitiveDateTime,
}

impl Query for SetMemberProfile {
    type Effect = Write<MemberEntity>;
}

impl Execute<PgSource> for SetMemberProfile {
    type Output = Option<MemberEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            MemberEntity,
            "sql/set_member_profile.sql",
            self.id as MemberId,
            self.display_name,
            self.set_locale,
            self.locale,
            self.at,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Change the username of an `active` or `suspended` member, at `at` (UTC).
/// `None` if no such member exists or it is in another state; a unique
/// violation if `username` is taken.
#[derive(Debug)]
pub struct SetMemberUsername {
    pub id: MemberId,
    pub username: String,
    pub at: PrimitiveDateTime,
}

impl Query for SetMemberUsername {
    type Effect = Write<MemberEntity>;
}

impl Execute<PgSource> for SetMemberUsername {
    type Output = Option<MemberEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            MemberEntity,
            r#"
            UPDATE "membership"."member"
            SET "username" = $2, "updated_at" = $3
            WHERE "id" = $1 AND "state" IN ('active', 'suspended')
            RETURNING
                "id" AS "id: MemberId", "state" AS "state: MemberState", "username",
                "display_name", "locale", "created_at", "updated_at", "deleted_at"
            "#,
            self.id as MemberId,
            self.username,
            self.at,
        )
        .fetch_optional(conn)
        .await
    }
}

/// How many root grants the member holds (`0` or `1`).
#[derive(Debug, Clone, Copy)]
pub struct MemberRootGrants {
    pub id: MemberId,
}

impl Query for MemberRootGrants {
    type Effect = Read<OrganizationRoleGrantEntity>;
}

impl Execute<PgSource> for MemberRootGrants {
    type Output = i64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let row = sqlx::query!(
            r#"
            SELECT count(*) AS "count!"
            FROM "membership"."organization_role_grant"
            WHERE "subject_id" = $1 AND "role_kind" = 'root'
            "#,
            self.id as MemberId,
        )
        .fetch_one(conn)
        .await?;
        Ok(row.count)
    }
}

/// The `active` member a person names when signing in: the one whose
/// username is `identifier`, or who has `identifier` as a verified contact
/// address, both compared without case. `None` for any other identifier.
///
/// A username never holds `@` and an address always does, so at most one
/// member matches. One statement whatever the identifier names, so it
/// takes as long for an unknown one.
#[derive(Debug)]
pub struct FindActiveMemberByIdentifier {
    pub identifier: String,
}

impl Query for FindActiveMemberByIdentifier {
    type Effect = (Read<MemberEntity>, Read<ContactAddressEntity>);
}

impl Execute<PgSource> for FindActiveMemberByIdentifier {
    type Output = Option<MemberId>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_scalar!("sql/find_active_member_by_identifier.sql", self.identifier,)
            .fetch_optional(conn)
            .await
    }
}

/// An active member's names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveMemberNames {
    pub id: MemberId,
    pub username: String,
    pub display_name: String,
}

/// The `active` member whose username is `username` (compared without
/// case); never one named by a contact address. `None` for any other
/// username.
#[derive(Debug)]
pub struct FindActiveMemberByUsername {
    pub username: String,
}

impl Query for FindActiveMemberByUsername {
    type Effect = Read<MemberEntity>;
}

impl Execute<PgSource> for FindActiveMemberByUsername {
    type Output = Option<ActiveMemberNames>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            ActiveMemberNames,
            r#"SELECT "id" AS "id: MemberId", "username" AS "username!", "display_name" AS "display_name!"
            FROM "membership"."member" WHERE "state" = 'active' AND "username" = lower($1)"#,
            self.username,
        )
        .fetch_optional(conn)
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::escape_like;

    #[test]
    fn like_wildcards_are_escaped() {
        assert_eq!(escape_like(r"a%b_c\d"), r"a\%b\_c\\d");
        assert_eq!(escape_like("plain"), "plain");
    }
}
