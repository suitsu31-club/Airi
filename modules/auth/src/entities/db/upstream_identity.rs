//! The `auth.upstream_identity` table: accounts at upstream providers,
//! each linked to the member it signs in. A row is deleted when its member
//! unlinks it, and with the member when the member is purged.

use super::upstream_provider::UpstreamProviderId;
use membership::entities::db::member::MemberId;
use sqlx::PgConnection;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// A row of `auth.upstream_identity`. `(provider_id, subject)` is unique;
/// `subject` has 1–255 bytes, `label` 1–320 characters.
#[derive(Debug, Clone)]
pub struct UpstreamIdentityEntity {
    pub id: Uuid,
    pub provider_id: UpstreamProviderId,
    pub subject: String,
    pub member_id: MemberId,
    pub label: Option<String>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC. `None`: never used to sign in since it was linked.
    pub last_used_at: Option<PrimitiveDateTime>,
}

impl Entity for UpstreamIdentityEntity {}

/// Link the account `subject` at `provider_id` to `member_id` at `at`.
/// Fails with a unique violation when the account is linked already, with a
/// foreign key violation if the provider or the member does not exist.
#[derive(Debug)]
pub struct InsertUpstreamIdentity {
    pub id: Uuid,
    pub provider_id: UpstreamProviderId,
    pub subject: String,
    pub member_id: MemberId,
    pub label: Option<String>,
    pub at: PrimitiveDateTime,
}

impl Query for InsertUpstreamIdentity {
    type Effect = Write<UpstreamIdentityEntity>;
}

impl Execute<PgSource> for InsertUpstreamIdentity {
    type Output = UpstreamIdentityEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            UpstreamIdentityEntity,
            r#"
            INSERT INTO "auth"."upstream_identity"
                ("id", "provider_id", "subject", "member_id", "label", "created_at")
            VALUES ($1, $2, $3, $4, $5, $6)
            RETURNING
                "id", "provider_id" AS "provider_id: UpstreamProviderId", "subject",
                "member_id" AS "member_id: MemberId", "label", "created_at", "last_used_at"
            "#,
            self.id,
            self.provider_id as UpstreamProviderId,
            self.subject,
            self.member_id as MemberId,
            self.label,
            self.at,
        )
        .fetch_one(conn)
        .await
    }
}

/// The identity of the account `subject` at `provider_id`.
#[derive(Debug)]
pub struct FindUpstreamIdentity {
    pub provider_id: UpstreamProviderId,
    pub subject: String,
}

impl Query for FindUpstreamIdentity {
    type Effect = Read<UpstreamIdentityEntity>;
}

impl Execute<PgSource> for FindUpstreamIdentity {
    type Output = Option<UpstreamIdentityEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            UpstreamIdentityEntity,
            r#"
            SELECT
                "id", "provider_id" AS "provider_id: UpstreamProviderId", "subject",
                "member_id" AS "member_id: MemberId", "label", "created_at", "last_used_at"
            FROM "auth"."upstream_identity"
            WHERE "provider_id" = $1 AND "subject" = $2
            "#,
            self.provider_id as UpstreamProviderId,
            self.subject,
        )
        .fetch_optional(conn)
        .await
    }
}

/// The identities of a member, oldest first.
#[derive(Debug, Clone, Copy)]
pub struct ListUpstreamIdentitiesOfMember {
    pub member_id: MemberId,
}

impl Query for ListUpstreamIdentitiesOfMember {
    type Effect = Read<UpstreamIdentityEntity>;
}

impl Execute<PgSource> for ListUpstreamIdentitiesOfMember {
    type Output = Vec<UpstreamIdentityEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            UpstreamIdentityEntity,
            r#"
            SELECT
                "id", "provider_id" AS "provider_id: UpstreamProviderId", "subject",
                "member_id" AS "member_id: MemberId", "label", "created_at", "last_used_at"
            FROM "auth"."upstream_identity"
            WHERE "member_id" = $1
            ORDER BY "id"
            "#,
            self.member_id as MemberId,
        )
        .fetch_all(conn)
        .await
    }
}

/// Record a sign-in with identity `id` at `at`, with the label the provider
/// gave this time.
#[derive(Debug)]
pub struct RecordUpstreamIdentityUse {
    pub id: Uuid,
    pub label: Option<String>,
    pub at: PrimitiveDateTime,
}

impl Query for RecordUpstreamIdentityUse {
    type Effect = Write<UpstreamIdentityEntity>;
}

impl Execute<PgSource> for RecordUpstreamIdentityUse {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query!(
            r#"
            UPDATE "auth"."upstream_identity"
            SET "label" = coalesce($2, "label"), "last_used_at" = $3
            WHERE "id" = $1
            "#,
            self.id,
            self.label,
            self.at,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

/// Lock every identity of `member_id` for the rest of the transaction;
/// their IDs.
#[derive(Debug, Clone, Copy)]
pub struct LockUpstreamIdentitiesOfMember {
    pub member_id: MemberId,
}

impl Query for LockUpstreamIdentitiesOfMember {
    type Effect = Write<UpstreamIdentityEntity>;
}

impl Execute<PgSource> for LockUpstreamIdentitiesOfMember {
    type Output = Vec<Uuid>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let rows = sqlx::query!(
            r#"SELECT "id" FROM "auth"."upstream_identity" WHERE "member_id" = $1 FOR UPDATE"#,
            self.member_id as MemberId,
        )
        .fetch_all(conn)
        .await?;
        Ok(rows.into_iter().map(|row| row.id).collect())
    }
}

/// Delete identity `id`.
#[derive(Debug, Clone, Copy)]
pub struct DeleteUpstreamIdentity {
    pub id: Uuid,
}

impl Query for DeleteUpstreamIdentity {
    type Effect = Write<UpstreamIdentityEntity>;
}

impl Execute<PgSource> for DeleteUpstreamIdentity {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query!(
            r#"DELETE FROM "auth"."upstream_identity" WHERE "id" = $1"#,
            self.id
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}
