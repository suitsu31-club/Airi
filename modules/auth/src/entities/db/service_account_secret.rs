//! The `auth.service_account_secret` table: the secrets service accounts
//! authenticate with. A row is deleted when its secret is revoked, and with
//! its service account when the account is purged.

use crate::utils::token::TokenHash;
use membership::entities::db::service_account::ServiceAccountId;
use sqlx::PgConnection;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// A row of `auth.service_account_secret`. `name` has 1–64 characters.
#[derive(Debug, Clone)]
pub struct ServiceAccountSecretEntity {
    pub id: Uuid,
    pub service_account_id: ServiceAccountId,
    pub name: String,
    pub secret_hash: TokenHash,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC. `None`: never expires.
    pub expires_at: Option<PrimitiveDateTime>,
    /// UTC. `None`: never used. At most a minute behind the last use.
    pub last_used_at: Option<PrimitiveDateTime>,
}

impl Entity for ServiceAccountSecretEntity {}

/// Add a secret created at `at`. Fails with a unique violation on a hash
/// collision, with a foreign key violation if the service account does not
/// exist.
#[derive(Debug)]
pub struct InsertSecret {
    pub id: Uuid,
    pub service_account_id: ServiceAccountId,
    pub name: String,
    pub secret_hash: TokenHash,
    pub at: PrimitiveDateTime,
    pub expires_at: Option<PrimitiveDateTime>,
}

impl Query for InsertSecret {
    type Effect = Write<ServiceAccountSecretEntity>;
}

impl Execute<PgSource> for InsertSecret {
    type Output = ServiceAccountSecretEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            ServiceAccountSecretEntity,
            r#"
            INSERT INTO "auth"."service_account_secret"
                ("id", "service_account_id", "name", "secret_hash", "created_at", "expires_at")
            VALUES ($1, $2, $3, $4, $5, $6)
            RETURNING
                "id", "service_account_id" AS "service_account_id: ServiceAccountId", "name",
                "secret_hash" AS "secret_hash: TokenHash", "created_at", "expires_at",
                "last_used_at"
            "#,
            self.id,
            self.service_account_id as ServiceAccountId,
            self.name,
            self.secret_hash as TokenHash,
            self.at,
            self.expires_at,
        )
        .fetch_one(conn)
        .await
    }
}

/// The secret that hashes to `secret_hash`.
#[derive(Debug, Clone, Copy)]
pub struct FindSecretByHash {
    pub secret_hash: TokenHash,
}

impl Query for FindSecretByHash {
    type Effect = Read<ServiceAccountSecretEntity>;
}

impl Execute<PgSource> for FindSecretByHash {
    type Output = Option<ServiceAccountSecretEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            ServiceAccountSecretEntity,
            r#"
            SELECT
                "id", "service_account_id" AS "service_account_id: ServiceAccountId", "name",
                "secret_hash" AS "secret_hash: TokenHash", "created_at", "expires_at",
                "last_used_at"
            FROM "auth"."service_account_secret"
            WHERE "secret_hash" = $1
            "#,
            self.secret_hash as TokenHash,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Record a use of secret `id` at `at`.
#[derive(Debug, Clone, Copy)]
pub struct TouchSecret {
    pub id: Uuid,
    pub at: PrimitiveDateTime,
}

impl Query for TouchSecret {
    type Effect = Write<ServiceAccountSecretEntity>;
}

impl Execute<PgSource> for TouchSecret {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query!(
            r#"UPDATE "auth"."service_account_secret" SET "last_used_at" = $2 WHERE "id" = $1"#,
            self.id,
            self.at,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

/// The secrets of a service account, newest first, expired ones included.
#[derive(Debug, Clone, Copy)]
pub struct ListSecretsOfServiceAccount {
    pub service_account_id: ServiceAccountId,
}

impl Query for ListSecretsOfServiceAccount {
    type Effect = Read<ServiceAccountSecretEntity>;
}

impl Execute<PgSource> for ListSecretsOfServiceAccount {
    type Output = Vec<ServiceAccountSecretEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            ServiceAccountSecretEntity,
            r#"
            SELECT
                "id", "service_account_id" AS "service_account_id: ServiceAccountId", "name",
                "secret_hash" AS "secret_hash: TokenHash", "created_at", "expires_at",
                "last_used_at"
            FROM "auth"."service_account_secret"
            WHERE "service_account_id" = $1
            ORDER BY "id" DESC
            "#,
            self.service_account_id as ServiceAccountId,
        )
        .fetch_all(conn)
        .await
    }
}

/// Delete secret `id` of `service_account_id`; its hash, or `None` if the
/// account has no such secret.
#[derive(Debug, Clone, Copy)]
pub struct DeleteSecret {
    pub id: Uuid,
    pub service_account_id: ServiceAccountId,
}

impl Query for DeleteSecret {
    type Effect = Write<ServiceAccountSecretEntity>;
}

impl Execute<PgSource> for DeleteSecret {
    type Output = Option<TokenHash>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let row = sqlx::query!(
            r#"
            DELETE FROM "auth"."service_account_secret"
            WHERE "id" = $1 AND "service_account_id" = $2
            RETURNING "secret_hash" AS "secret_hash: TokenHash"
            "#,
            self.id,
            self.service_account_id as ServiceAccountId,
        )
        .fetch_optional(conn)
        .await?;
        Ok(row.map(|row| row.secret_hash))
    }
}

/// Lock secret `id` of `service_account_id` for the rest of the
/// transaction; `None` if the account has no such secret.
#[derive(Debug, Clone, Copy)]
pub struct LockSecret {
    pub id: Uuid,
    pub service_account_id: ServiceAccountId,
}

impl Query for LockSecret {
    type Effect = Write<ServiceAccountSecretEntity>;
}

impl Execute<PgSource> for LockSecret {
    type Output = Option<ServiceAccountSecretEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            ServiceAccountSecretEntity,
            r#"
            SELECT
                "id", "service_account_id" AS "service_account_id: ServiceAccountId", "name",
                "secret_hash" AS "secret_hash: TokenHash", "created_at", "expires_at",
                "last_used_at"
            FROM "auth"."service_account_secret"
            WHERE "id" = $1 AND "service_account_id" = $2
            FOR UPDATE
            "#,
            self.id,
            self.service_account_id as ServiceAccountId,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Make secret `id` expire at `expires_at`.
#[derive(Debug, Clone, Copy)]
pub struct SetSecretExpiry {
    pub id: Uuid,
    pub expires_at: PrimitiveDateTime,
}

impl Query for SetSecretExpiry {
    type Effect = Write<ServiceAccountSecretEntity>;
}

impl Execute<PgSource> for SetSecretExpiry {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query!(
            r#"UPDATE "auth"."service_account_secret" SET "expires_at" = $2 WHERE "id" = $1"#,
            self.id,
            self.expires_at,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}
