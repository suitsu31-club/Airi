//! The `membership.contact_address` table: a member's email addresses.
//! Email is a contact attribute, not the identity. Purging the member
//! deletes them.

use crate::entities::db::member::MemberId;
use sqlx::PgConnection;
use time::PrimitiveDateTime;
use type_safe_data::mail::EmailAddress;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct ContactAddressId(pub Uuid);

impl ContactAddressId {
    /// A fresh, time-ordered ID.
    pub fn generate() -> Self {
        Self(Uuid::now_v7())
    }
}

/// A row of `membership.contact_address`.
///
/// Addresses compare without case: a member has each address once, a
/// verified address belongs to one member only, and a member has at most one
/// primary address and at most one notification address, which is verified.
#[derive(Debug, Clone)]
pub struct ContactAddressEntity {
    pub id: ContactAddressId,
    pub member_id: MemberId,
    pub address: EmailAddress,
    pub verified: bool,
    pub is_primary: bool,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// The member receives notices on this address only.
    pub is_notification: bool,
}

impl Entity for ContactAddressEntity {}

/// The addresses of `members`, by member, oldest first.
#[derive(Debug)]
pub struct ListContactAddresses {
    pub members: Vec<MemberId>,
}

impl Query for ListContactAddresses {
    type Effect = Read<ContactAddressEntity>;
}

impl Execute<PgSource> for ListContactAddresses {
    type Output = Vec<ContactAddressEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let members: Vec<Uuid> = self.members.into_iter().map(|id| id.0).collect();
        sqlx::query_as!(
            ContactAddressEntity,
            r#"
            SELECT
                "id" AS "id: ContactAddressId", "member_id" AS "member_id: MemberId",
                "address" AS "address: EmailAddress", "verified", "is_primary", "created_at",
                "is_notification"
            FROM "membership"."contact_address"
            WHERE "member_id" = ANY($1)
            ORDER BY "member_id", "created_at", "id"
            "#,
            &members[..],
        )
        .fetch_all(conn)
        .await
    }
}

/// Add an address to an existing member; it becomes the primary address
/// when the member has none yet. Fails with a unique violation if the
/// member has the address already, or if it is `verified` and verified for
/// another member; with a foreign key violation if the member doesn't
/// exist.
#[derive(Debug)]
pub struct InsertContactAddress {
    pub id: ContactAddressId,
    pub member: MemberId,
    pub address: EmailAddress,
    pub verified: bool,
}

impl Query for InsertContactAddress {
    type Effect = Write<ContactAddressEntity>;
}

impl Execute<PgSource> for InsertContactAddress {
    type Output = ContactAddressEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            ContactAddressEntity,
            "sql/insert_contact_address.sql",
            self.id as ContactAddressId,
            self.member as MemberId,
            self.address as EmailAddress,
            self.verified,
        )
        .fetch_one(conn)
        .await
    }
}

/// Remove an address of `member`. Rows deleted: `0` if the member has no
/// such address.
#[derive(Debug, Clone, Copy)]
pub struct DeleteContactAddress {
    pub member: MemberId,
    pub id: ContactAddressId,
}

impl Query for DeleteContactAddress {
    type Effect = Write<ContactAddressEntity>;
}

impl Execute<PgSource> for DeleteContactAddress {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"
            DELETE FROM "membership"."contact_address"
            WHERE "id" = $1 AND "member_id" = $2
            "#,
            self.id as ContactAddressId,
            self.member as MemberId,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// Make no address of `member` primary.
#[derive(Debug, Clone, Copy)]
pub struct ClearPrimaryContactAddress {
    pub member: MemberId,
}

impl Query for ClearPrimaryContactAddress {
    type Effect = Write<ContactAddressEntity>;
}

impl Execute<PgSource> for ClearPrimaryContactAddress {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"
            UPDATE "membership"."contact_address" SET "is_primary" = false
            WHERE "member_id" = $1 AND "is_primary"
            "#,
            self.member as MemberId,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// Make an address of `member` primary. Run it after
/// [`ClearPrimaryContactAddress`] in the same transaction. Rows updated: `0`
/// if the member has no such address.
#[derive(Debug, Clone, Copy)]
pub struct MarkPrimaryContactAddress {
    pub member: MemberId,
    pub id: ContactAddressId,
}

impl Query for MarkPrimaryContactAddress {
    type Effect = Write<ContactAddressEntity>;
}

impl Execute<PgSource> for MarkPrimaryContactAddress {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"
            UPDATE "membership"."contact_address" SET "is_primary" = true
            WHERE "id" = $1 AND "member_id" = $2
            "#,
            self.id as ContactAddressId,
            self.member as MemberId,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// Mark an address of `member` verified. Rows updated: `0` if the member has
/// no such address; a unique violation if the address is verified for
/// another member.
#[derive(Debug, Clone, Copy)]
pub struct SetContactAddressVerified {
    pub member: MemberId,
    pub id: ContactAddressId,
}

impl Query for SetContactAddressVerified {
    type Effect = Write<ContactAddressEntity>;
}

impl Execute<PgSource> for SetContactAddressVerified {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"
            UPDATE "membership"."contact_address" SET "verified" = true
            WHERE "id" = $1 AND "member_id" = $2
            "#,
            self.id as ContactAddressId,
            self.member as MemberId,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// Make no address of `member` its notification address.
#[derive(Debug, Clone, Copy)]
pub struct ClearNotificationContactAddress {
    pub member: MemberId,
}

impl Query for ClearNotificationContactAddress {
    type Effect = Write<ContactAddressEntity>;
}

impl Execute<PgSource> for ClearNotificationContactAddress {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"
            UPDATE "membership"."contact_address" SET "is_notification" = false
            WHERE "member_id" = $1 AND "is_notification"
            "#,
            self.member as MemberId,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// Make an address of `member` its notification address. Run it after
/// [`ClearNotificationContactAddress`] in the same transaction. Rows
/// updated: `0` if the member has no such address; a check violation if
/// the address isn't verified.
#[derive(Debug, Clone, Copy)]
pub struct MarkNotificationContactAddress {
    pub member: MemberId,
    pub id: ContactAddressId,
}

impl Query for MarkNotificationContactAddress {
    type Effect = Write<ContactAddressEntity>;
}

impl Execute<PgSource> for MarkNotificationContactAddress {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"
            UPDATE "membership"."contact_address" SET "is_notification" = true
            WHERE "id" = $1 AND "member_id" = $2
            "#,
            self.id as ContactAddressId,
            self.member as MemberId,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}
