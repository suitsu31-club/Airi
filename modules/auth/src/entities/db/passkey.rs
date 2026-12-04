//! The `auth.passkey` table: the passkeys members sign in with. A row is
//! deleted by its member, and with the member when the member is purged.

use membership::entities::db::member::MemberId;
use sqlx::PgConnection;
use sqlx::types::Json;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};
use webauthn_rs::prelude::Passkey;

/// A row of `auth.passkey`. `credential_id` is the ID of `credential` and
/// unique across members; `name` has 1–64 characters; `backup_state`
/// implies `backup_eligible`.
#[derive(Debug, Clone)]
pub struct PasskeyEntity {
    pub id: Uuid,
    pub member_id: MemberId,
    pub credential_id: Vec<u8>,
    pub credential: Json<Passkey>,
    pub name: String,
    /// A `u32`; `0` for an authenticator that keeps no counter.
    pub sign_count: i64,
    pub backup_eligible: bool,
    /// As of the last use.
    pub backup_state: bool,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC. `None`: never used to sign in.
    pub last_used_at: Option<PrimitiveDateTime>,
}

impl Entity for PasskeyEntity {}

/// Add a passkey registered at `at`. Fails with a unique violation when the
/// credential is registered already, with a foreign key violation if the
/// member does not exist.
#[derive(Debug)]
pub struct InsertPasskey {
    pub id: Uuid,
    pub member_id: MemberId,
    pub credential_id: Vec<u8>,
    pub credential: Json<Passkey>,
    pub name: String,
    pub sign_count: i64,
    pub backup_eligible: bool,
    pub backup_state: bool,
    pub at: PrimitiveDateTime,
}

impl Query for InsertPasskey {
    type Effect = Write<PasskeyEntity>;
}

impl Execute<PgSource> for InsertPasskey {
    type Output = PasskeyEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            PasskeyEntity,
            r#"
            INSERT INTO "auth"."passkey"
                ("id", "member_id", "credential_id", "credential", "name", "sign_count",
                 "backup_eligible", "backup_state", "created_at")
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
            RETURNING
                "id", "member_id" AS "member_id: MemberId", "credential_id",
                "credential" AS "credential: Json<Passkey>", "name", "sign_count",
                "backup_eligible", "backup_state", "created_at", "last_used_at"
            "#,
            self.id,
            self.member_id as MemberId,
            self.credential_id,
            self.credential as Json<Passkey>,
            self.name,
            self.sign_count,
            self.backup_eligible,
            self.backup_state,
            self.at,
        )
        .fetch_one(conn)
        .await
    }
}

/// The passkey whose credential ID is `credential_id`.
#[derive(Debug)]
pub struct FindPasskeyByCredentialId {
    pub credential_id: Vec<u8>,
}

impl Query for FindPasskeyByCredentialId {
    type Effect = Read<PasskeyEntity>;
}

impl Execute<PgSource> for FindPasskeyByCredentialId {
    type Output = Option<PasskeyEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            PasskeyEntity,
            r#"
            SELECT
                "id", "member_id" AS "member_id: MemberId", "credential_id",
                "credential" AS "credential: Json<Passkey>", "name", "sign_count",
                "backup_eligible", "backup_state", "created_at", "last_used_at"
            FROM "auth"."passkey"
            WHERE "credential_id" = $1
            "#,
            self.credential_id,
        )
        .fetch_optional(conn)
        .await
    }
}

/// The passkeys of a member, oldest first.
#[derive(Debug, Clone, Copy)]
pub struct ListPasskeysOfMember {
    pub member_id: MemberId,
}

impl Query for ListPasskeysOfMember {
    type Effect = Read<PasskeyEntity>;
}

impl Execute<PgSource> for ListPasskeysOfMember {
    type Output = Vec<PasskeyEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            PasskeyEntity,
            r#"
            SELECT
                "id", "member_id" AS "member_id: MemberId", "credential_id",
                "credential" AS "credential: Json<Passkey>", "name", "sign_count",
                "backup_eligible", "backup_state", "created_at", "last_used_at"
            FROM "auth"."passkey"
            WHERE "member_id" = $1
            ORDER BY "id"
            "#,
            self.member_id as MemberId,
        )
        .fetch_all(conn)
        .await
    }
}

/// Record a sign-in with passkey `id` at `at`, with the credential, counter
/// and flags it left. `false`, recording nothing, unless `sign_count` is
/// past the stored counter, or both are `0` (an authenticator that keeps no
/// counter): of two uses that verified against the same counter, only one
/// is recorded, since one of them is a clone.
#[derive(Debug)]
pub struct RecordPasskeyUse {
    pub id: Uuid,
    pub credential: Json<Passkey>,
    pub sign_count: i64,
    pub backup_eligible: bool,
    pub backup_state: bool,
    pub at: PrimitiveDateTime,
}

impl Query for RecordPasskeyUse {
    type Effect = Write<PasskeyEntity>;
}

impl Execute<PgSource> for RecordPasskeyUse {
    type Output = bool;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let recorded = sqlx::query_file!(
            "sql/record_passkey_use.sql",
            self.id,
            self.credential as Json<Passkey>,
            self.sign_count,
            self.backup_eligible,
            self.backup_state,
            self.at,
        )
        .fetch_optional(conn)
        .await?;
        Ok(recorded.is_some())
    }
}

/// Rename passkey `id` of `member_id`; the renamed row, or `None` if the
/// member has no such passkey.
#[derive(Debug)]
pub struct SetPasskeyName {
    pub id: Uuid,
    pub member_id: MemberId,
    pub name: String,
}

impl Query for SetPasskeyName {
    type Effect = Write<PasskeyEntity>;
}

impl Execute<PgSource> for SetPasskeyName {
    type Output = Option<PasskeyEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            PasskeyEntity,
            r#"
            UPDATE "auth"."passkey" SET "name" = $3
            WHERE "id" = $1 AND "member_id" = $2
            RETURNING
                "id", "member_id" AS "member_id: MemberId", "credential_id",
                "credential" AS "credential: Json<Passkey>", "name", "sign_count",
                "backup_eligible", "backup_state", "created_at", "last_used_at"
            "#,
            self.id,
            self.member_id as MemberId,
            self.name,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Lock every passkey of `member_id` for the rest of the transaction;
/// their IDs.
#[derive(Debug, Clone, Copy)]
pub struct LockPasskeysOfMember {
    pub member_id: MemberId,
}

impl Query for LockPasskeysOfMember {
    type Effect = Write<PasskeyEntity>;
}

impl Execute<PgSource> for LockPasskeysOfMember {
    type Output = Vec<Uuid>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let rows = sqlx::query!(
            r#"SELECT "id" FROM "auth"."passkey" WHERE "member_id" = $1 FOR UPDATE"#,
            self.member_id as MemberId,
        )
        .fetch_all(conn)
        .await?;
        Ok(rows.into_iter().map(|row| row.id).collect())
    }
}

/// Delete passkey `id`.
#[derive(Debug, Clone, Copy)]
pub struct DeletePasskey {
    pub id: Uuid,
}

impl Query for DeletePasskey {
    type Effect = Write<PasskeyEntity>;
}

impl Execute<PgSource> for DeletePasskey {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query!(r#"DELETE FROM "auth"."passkey" WHERE "id" = $1"#, self.id)
            .execute(conn)
            .await?;
        Ok(())
    }
}
