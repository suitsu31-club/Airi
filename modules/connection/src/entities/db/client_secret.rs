//! The `connection.oidc_client_secret` table: the secrets a confidential
//! client authenticates with. Deleted with its client.

use crate::entities::db::application::ApplicationId;
use crate::utils::token::TokenHash;
use sqlx::PgConnection;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// A row of `connection.oidc_client_secret`. `secret_hash` is unique.
#[derive(Debug, Clone)]
pub struct ClientSecretEntity {
    pub id: Uuid,
    pub application_id: ApplicationId,
    pub secret_hash: TokenHash,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC. `None`: valid until a rotation sets an end.
    pub expires_at: Option<PrimitiveDateTime>,
}

impl Entity for ClientSecretEntity {}

/// Whether a secret that expires at `expires_at` is valid at `now`.
pub fn is_live(expires_at: Option<PrimitiveDateTime>, now: PrimitiveDateTime) -> bool {
    expires_at.is_none_or(|at| at > now)
}

/// Add a secret created at `now`. Fails with a unique violation on a hash
/// collision, with a foreign key violation if the client doesn't exist.
#[derive(Debug, Clone, Copy)]
pub struct InsertClientSecret {
    pub id: Uuid,
    pub application_id: ApplicationId,
    pub secret_hash: TokenHash,
    pub now: PrimitiveDateTime,
}

impl Query for InsertClientSecret {
    type Effect = Write<ClientSecretEntity>;
}

impl Execute<PgSource> for InsertClientSecret {
    type Output = ClientSecretEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            ClientSecretEntity,
            r#"
            INSERT INTO "connection"."oidc_client_secret"
                ("id", "application_id", "secret_hash", "created_at")
            VALUES ($1, $2, $3, $4)
            RETURNING
                "id", "application_id" AS "application_id: ApplicationId",
                "secret_hash" AS "secret_hash: TokenHash", "created_at", "expires_at"
            "#,
            self.id,
            self.application_id as ApplicationId,
            self.secret_hash as TokenHash,
            self.now,
        )
        .fetch_one(conn)
        .await
    }
}

/// The secrets of a client, newest first, expired ones included.
#[derive(Debug, Clone, Copy)]
pub struct ClientSecretsOf {
    pub application_id: ApplicationId,
}

impl Query for ClientSecretsOf {
    type Effect = Read<ClientSecretEntity>;
}

impl Execute<PgSource> for ClientSecretsOf {
    type Output = Vec<ClientSecretEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            ClientSecretEntity,
            r#"
            SELECT
                "id", "application_id" AS "application_id: ApplicationId",
                "secret_hash" AS "secret_hash: TokenHash", "created_at", "expires_at"
            FROM "connection"."oidc_client_secret"
            WHERE "application_id" = $1
            ORDER BY "created_at" DESC
            "#,
            self.application_id as ApplicationId,
        )
        .fetch_all(conn)
        .await
    }
}

/// The secret that hashes to `secret_hash`, expired or not.
#[derive(Debug, Clone, Copy)]
pub struct FindClientSecretByHash {
    pub secret_hash: TokenHash,
}

impl Query for FindClientSecretByHash {
    type Effect = Read<ClientSecretEntity>;
}

impl Execute<PgSource> for FindClientSecretByHash {
    type Output = Option<ClientSecretEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            ClientSecretEntity,
            r#"
            SELECT
                "id", "application_id" AS "application_id: ApplicationId",
                "secret_hash" AS "secret_hash: TokenHash", "created_at", "expires_at"
            FROM "connection"."oidc_client_secret"
            WHERE "secret_hash" = $1
            "#,
            self.secret_hash as TokenHash,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Delete every secret of a client but `keep`.
#[derive(Debug, Clone, Copy)]
pub struct DeleteClientSecretsExcept {
    pub application_id: ApplicationId,
    pub keep: Uuid,
}

impl Query for DeleteClientSecretsExcept {
    type Effect = Write<ClientSecretEntity>;
}

impl Execute<PgSource> for DeleteClientSecretsExcept {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query!(
            r#"
            DELETE FROM "connection"."oidc_client_secret"
            WHERE "application_id" = $1 AND "id" <> $2
            "#,
            self.application_id as ApplicationId,
            self.keep,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

/// Make secret `id` expire at `expires_at`.
#[derive(Debug, Clone, Copy)]
pub struct SetClientSecretExpiry {
    pub id: Uuid,
    pub expires_at: PrimitiveDateTime,
}

impl Query for SetClientSecretExpiry {
    type Effect = Write<ClientSecretEntity>;
}

impl Execute<PgSource> for SetClientSecretExpiry {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query!(
            r#"UPDATE "connection"."oidc_client_secret" SET "expires_at" = $2 WHERE "id" = $1"#,
            self.id,
            self.expires_at,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn a_secret_lives_until_its_expiry() {
        let now = datetime!(2026-12-01 00:00);
        assert!(is_live(None, now));
        assert!(is_live(Some(now + time::Duration::SECOND), now));
        assert!(!is_live(Some(now), now));
        assert!(!is_live(Some(now - time::Duration::SECOND), now));
    }
}
