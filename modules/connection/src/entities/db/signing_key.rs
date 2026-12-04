//! The `connection.signing_key` table: the RSA keys that sign tokens, and
//! where each is in its rotation.

use sqlx::PgConnection;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

text_enum! {
    /// Where a key is in its rotation.
    pub enum SigningKeyState ("signing key state") {
        /// Published, not signing yet.
        Pending = "pending",
        /// Signs every new token; published.
        Active = "active",
        /// No longer signs; published until `retire_at`.
        Retiring = "retiring",
        /// Unpublished; its private key is gone.
        Retired = "retired",
    }
}

/// A row of `connection.signing_key`.
///
/// At most one key is active and at most one pending. `private_key` is
/// `None` exactly when retired; `activated_at` is `None` exactly when
/// pending; `retire_at` is set exactly when retiring or retired;
/// `retired_at` exactly when retired.
#[derive(Debug, Clone)]
pub struct SigningKeyEntity {
    /// Also the JWK `kid`.
    pub id: Uuid,
    pub state: SigningKeyState,
    /// PKCS#8 DER of the RSA-2048 private key.
    pub private_key: Option<Vec<u8>>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC.
    pub activated_at: Option<PrimitiveDateTime>,
    /// UTC. When the last token it signed expires.
    pub retire_at: Option<PrimitiveDateTime>,
    /// UTC.
    pub retired_at: Option<PrimitiveDateTime>,
}

impl Entity for SigningKeyEntity {}

/// Add a key created at `now`, `Active` (activated at `now`) or `Pending`.
/// `None` if a key in that state exists already.
#[derive(Debug)]
pub struct InsertSigningKey {
    pub id: Uuid,
    pub state: SigningKeyState,
    pub private_key: Vec<u8>,
    pub now: PrimitiveDateTime,
}

impl Query for InsertSigningKey {
    type Effect = Write<SigningKeyEntity>;
}

impl Execute<PgSource> for InsertSigningKey {
    type Output = Option<SigningKeyEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let activated_at = (self.state == SigningKeyState::Active).then_some(self.now);
        sqlx::query_as!(
            SigningKeyEntity,
            r#"
            INSERT INTO "connection"."signing_key"
                ("id", "state", "private_key", "created_at", "activated_at")
            VALUES ($1, $2, $3, $4, $5)
            ON CONFLICT DO NOTHING
            RETURNING
                "id", "state" AS "state: SigningKeyState", "private_key", "created_at",
                "activated_at", "retire_at", "retired_at"
            "#,
            self.id,
            self.state as SigningKeyState,
            self.private_key,
            self.now,
            activated_at,
        )
        .fetch_optional(conn)
        .await
    }
}

/// The key in `state`, if any. Meant for `Active` and `Pending`, of which
/// there is at most one.
#[derive(Debug, Clone, Copy)]
pub struct FindSigningKeyInState {
    pub state: SigningKeyState,
}

impl Query for FindSigningKeyInState {
    type Effect = Read<SigningKeyEntity>;
}

impl Execute<PgSource> for FindSigningKeyInState {
    type Output = Option<SigningKeyEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            SigningKeyEntity,
            r#"
            SELECT
                "id", "state" AS "state: SigningKeyState", "private_key", "created_at",
                "activated_at", "retire_at", "retired_at"
            FROM "connection"."signing_key"
            WHERE "state" = $1
            LIMIT 1
            "#,
            self.state as SigningKeyState,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Every key not retired yet, oldest first.
#[derive(Debug, Clone, Copy)]
pub struct UnretiredSigningKeys;

impl Query for UnretiredSigningKeys {
    type Effect = Read<SigningKeyEntity>;
}

impl Execute<PgSource> for UnretiredSigningKeys {
    type Output = Vec<SigningKeyEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            SigningKeyEntity,
            r#"
            SELECT
                "id", "state" AS "state: SigningKeyState", "private_key", "created_at",
                "activated_at", "retire_at", "retired_at"
            FROM "connection"."signing_key"
            WHERE "state" <> 'retired'
            ORDER BY "created_at"
            "#,
        )
        .fetch_all(conn)
        .await
    }
}

/// Every key, newest first.
#[derive(Debug, Clone, Copy)]
pub struct AllSigningKeys;

impl Query for AllSigningKeys {
    type Effect = Read<SigningKeyEntity>;
}

impl Execute<PgSource> for AllSigningKeys {
    type Output = Vec<SigningKeyEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            SigningKeyEntity,
            r#"
            SELECT
                "id", "state" AS "state: SigningKeyState", "private_key", "created_at",
                "activated_at", "retire_at", "retired_at"
            FROM "connection"."signing_key"
            ORDER BY "created_at" DESC
            "#,
        )
        .fetch_all(conn)
        .await
    }
}

/// The active key `id` stops signing and stays published until
/// `retire_at`. How many rows changed: 0 if it is not active.
#[derive(Debug, Clone, Copy)]
pub struct StartRetiring {
    pub id: Uuid,
    pub retire_at: PrimitiveDateTime,
}

impl Query for StartRetiring {
    type Effect = Write<SigningKeyEntity>;
}

impl Execute<PgSource> for StartRetiring {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"
            UPDATE "connection"."signing_key" SET "state" = 'retiring', "retire_at" = $2
            WHERE "id" = $1 AND "state" = 'active'
            "#,
            self.id,
            self.retire_at,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// The pending key `id` starts signing at `now`. How many rows changed: 0
/// if it is not pending.
#[derive(Debug, Clone, Copy)]
pub struct Activate {
    pub id: Uuid,
    pub now: PrimitiveDateTime,
}

impl Query for Activate {
    type Effect = Write<SigningKeyEntity>;
}

impl Execute<PgSource> for Activate {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"
            UPDATE "connection"."signing_key" SET "state" = 'active', "activated_at" = $2
            WHERE "id" = $1 AND "state" = 'pending'
            "#,
            self.id,
            self.now,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// The listed retiring keys are retired at `now`, and their private keys
/// erased. How many rows changed.
#[derive(Debug, Clone)]
pub struct FinishRetiring {
    pub ids: Vec<Uuid>,
    pub now: PrimitiveDateTime,
}

impl Query for FinishRetiring {
    type Effect = Write<SigningKeyEntity>;
}

impl Execute<PgSource> for FinishRetiring {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"
            UPDATE "connection"."signing_key"
            SET "state" = 'retired', "private_key" = NULL, "retired_at" = $2
            WHERE "id" = ANY($1) AND "state" = 'retiring'
            "#,
            &self.ids,
            self.now,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}
