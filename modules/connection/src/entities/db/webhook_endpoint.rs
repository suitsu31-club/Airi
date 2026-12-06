//! The `connection.webhook_endpoint` table: the external HTTP endpoints that
//! receive lifecycle events.
//!
//! The secret is stored encrypted and bound to the endpoint's ID
//! ([`WebhookEndpointId::secret_associated_data`]), so a ciphertext copied
//! into another row fails to decrypt.

use sqlx::PgConnection;
use time::PrimitiveDateTime;
use type_safe_data::encryption::{DefaultSymmetricEncryption, EncryptedString};
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// An encrypted webhook secret: the whole `whsec_…` string.
pub type WebhookSecret = EncryptedString<DefaultSymmetricEncryption>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct WebhookEndpointId(pub Uuid);

impl WebhookEndpointId {
    /// A fresh, time-ordered ID. Generate it before encrypting the new
    /// endpoint's secret.
    pub fn generate() -> Self {
        Self(Uuid::now_v7())
    }

    /// Associated data of this endpoint's encrypted secret.
    pub fn secret_associated_data(self) -> Vec<u8> {
        [
            b"connection.webhook_endpoint.secret:".as_slice(),
            self.0.as_bytes(),
        ]
        .concat()
    }
}

/// A row of `connection.webhook_endpoint`. `url` has 1–2048 bytes;
/// `event_types` has 1–32 entries; `disabled_at` is set only while the
/// endpoint is disabled, and only when failing deliveries disabled it.
#[derive(Debug, Clone)]
pub struct WebhookEndpointEntity {
    pub id: WebhookEndpointId,
    pub url: String,
    pub secret_encrypted: WebhookSecret,
    pub event_types: Vec<String>,
    pub enabled: bool,
    /// UTC; when failing deliveries disabled the endpoint.
    pub disabled_at: Option<PrimitiveDateTime>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC.
    pub updated_at: PrimitiveDateTime,
}

impl Entity for WebhookEndpointEntity {}

/// Register an enabled endpoint at `at`.
#[derive(Debug)]
pub struct InsertWebhookEndpoint {
    /// From [`WebhookEndpointId::generate`], the ID `secret` is bound to.
    pub id: WebhookEndpointId,
    pub url: String,
    pub secret: WebhookSecret,
    pub event_types: Vec<String>,
    pub at: PrimitiveDateTime,
}

impl Query for InsertWebhookEndpoint {
    type Effect = Write<WebhookEndpointEntity>;
}

impl Execute<PgSource> for InsertWebhookEndpoint {
    type Output = WebhookEndpointEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            WebhookEndpointEntity,
            r#"
            INSERT INTO "connection"."webhook_endpoint"
                ("id", "url", "secret_encrypted", "event_types", "created_at", "updated_at")
            VALUES ($1, $2, $3, $4, $5, $5)
            RETURNING
                "id" AS "id: WebhookEndpointId", "url",
                "secret_encrypted" AS "secret_encrypted: WebhookSecret",
                "event_types", "enabled", "disabled_at", "created_at", "updated_at"
            "#,
            self.id as WebhookEndpointId,
            self.url,
            self.secret as WebhookSecret,
            &self.event_types,
            self.at,
        )
        .fetch_one(conn)
        .await
    }
}

/// Endpoint `id`, if it exists.
#[derive(Debug, Clone, Copy)]
pub struct FindWebhookEndpoint {
    pub id: WebhookEndpointId,
}

impl Query for FindWebhookEndpoint {
    type Effect = Read<WebhookEndpointEntity>;
}

impl Execute<PgSource> for FindWebhookEndpoint {
    type Output = Option<WebhookEndpointEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            WebhookEndpointEntity,
            r#"
            SELECT
                "id" AS "id: WebhookEndpointId", "url",
                "secret_encrypted" AS "secret_encrypted: WebhookSecret",
                "event_types", "enabled", "disabled_at", "created_at", "updated_at"
            FROM "connection"."webhook_endpoint"
            WHERE "id" = $1
            "#,
            self.id as WebhookEndpointId,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Every endpoint, oldest first.
#[derive(Debug, Clone, Copy)]
pub struct ListWebhookEndpoints;

impl Query for ListWebhookEndpoints {
    type Effect = Read<WebhookEndpointEntity>;
}

impl Execute<PgSource> for ListWebhookEndpoints {
    type Output = Vec<WebhookEndpointEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            WebhookEndpointEntity,
            r#"
            SELECT
                "id" AS "id: WebhookEndpointId", "url",
                "secret_encrypted" AS "secret_encrypted: WebhookSecret",
                "event_types", "enabled", "disabled_at", "created_at", "updated_at"
            FROM "connection"."webhook_endpoint"
            ORDER BY "id"
            "#,
        )
        .fetch_all(conn)
        .await
    }
}

/// Change endpoint `id` at `at`. Enabling it clears `disabled_at`; its
/// secret stays. The changed row, or `None` if there is no such endpoint.
#[derive(Debug)]
pub struct UpdateWebhookEndpoint {
    pub id: WebhookEndpointId,
    pub url: String,
    pub event_types: Vec<String>,
    pub enabled: bool,
    pub at: PrimitiveDateTime,
}

impl Query for UpdateWebhookEndpoint {
    type Effect = Write<WebhookEndpointEntity>;
}

impl Execute<PgSource> for UpdateWebhookEndpoint {
    type Output = Option<WebhookEndpointEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            WebhookEndpointEntity,
            r#"
            UPDATE "connection"."webhook_endpoint"
            SET "url" = $2, "event_types" = $3, "enabled" = $4,
                "disabled_at" = CASE WHEN $4 THEN NULL ELSE "disabled_at" END, "updated_at" = $5
            WHERE "id" = $1
            RETURNING
                "id" AS "id: WebhookEndpointId", "url",
                "secret_encrypted" AS "secret_encrypted: WebhookSecret",
                "event_types", "enabled", "disabled_at", "created_at", "updated_at"
            "#,
            self.id as WebhookEndpointId,
            self.url,
            &self.event_types,
            self.enabled,
            self.at,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Replace endpoint `id`'s secret at `at`. The number of rows changed: 0
/// for an unknown endpoint.
#[derive(Debug)]
pub struct SetWebhookSecret {
    pub id: WebhookEndpointId,
    /// Bound to `id`.
    pub secret: WebhookSecret,
    pub at: PrimitiveDateTime,
}

impl Query for SetWebhookSecret {
    type Effect = Write<WebhookEndpointEntity>;
}

impl Execute<PgSource> for SetWebhookSecret {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"
            UPDATE "connection"."webhook_endpoint"
            SET "secret_encrypted" = $2, "updated_at" = $3
            WHERE "id" = $1
            "#,
            self.id as WebhookEndpointId,
            self.secret as WebhookSecret,
            self.at,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// Delete endpoint `id` with its deliveries. The number of rows deleted: 0
/// for an unknown endpoint.
#[derive(Debug, Clone, Copy)]
pub struct DeleteWebhookEndpoint {
    pub id: WebhookEndpointId,
}

impl Query for DeleteWebhookEndpoint {
    type Effect = Write<WebhookEndpointEntity>;
}

impl Execute<PgSource> for DeleteWebhookEndpoint {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"DELETE FROM "connection"."webhook_endpoint" WHERE "id" = $1"#,
            self.id as WebhookEndpointId,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// Disable endpoint `id` at `at` because its deliveries kept failing. Its
/// URL if this disabled it, `None` if it was already disabled or is gone,
/// so a disable is announced once.
#[derive(Debug, Clone, Copy)]
pub struct DisableWebhookEndpoint {
    pub id: WebhookEndpointId,
    pub at: PrimitiveDateTime,
}

impl Query for DisableWebhookEndpoint {
    type Effect = Write<WebhookEndpointEntity>;
}

impl Execute<PgSource> for DisableWebhookEndpoint {
    type Output = Option<String>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_scalar!(
            r#"
            UPDATE "connection"."webhook_endpoint"
            SET "enabled" = false, "disabled_at" = $2, "updated_at" = $2
            WHERE "id" = $1 AND "enabled"
            RETURNING "url"
            "#,
            self.id as WebhookEndpointId,
            self.at,
        )
        .fetch_optional(conn)
        .await
    }
}
