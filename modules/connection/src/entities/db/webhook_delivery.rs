//! The `connection.webhook_delivery` table: one event's delivery to one
//! endpoint. A pending row is the outbox the dispatcher works through; a
//! delivered or failed row is the log. Deleted with its endpoint.

use crate::entities::db::webhook_endpoint::{
    WebhookEndpointEntity, WebhookEndpointId, WebhookSecret,
};
use sqlx::PgConnection;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

text_enum! {
    /// Where a delivery is.
    pub enum DeliveryStatus ("webhook_delivery.status") {
        /// Waiting for its next attempt.
        Pending = "pending",
        /// An attempt got a `2xx` answer.
        Delivered = "delivered",
        /// Every attempt failed, or the endpoint was disabled first.
        Failed = "failed",
    }
}

/// A row of `connection.webhook_delivery`. `next_attempt_at` is set exactly
/// while [`Pending`](DeliveryStatus::Pending); `error` has 1–500
/// characters. The `last_attempt_at`, `response_status`, `duration_ms` and
/// `error` columns describe the last attempt only.
#[derive(Debug, Clone)]
pub struct WebhookDeliveryEntity {
    pub endpoint_id: WebhookEndpointId,
    /// UUID v7: the `webhook-id` header and the payload's `id`.
    pub event_id: Uuid,
    pub event_type: String,
    /// The exact body that is signed and sent.
    pub payload: String,
    pub status: DeliveryStatus,
    pub attempts: i32,
    /// UTC; the retry time, or the lease while an attempt is in flight.
    pub next_attempt_at: Option<PrimitiveDateTime>,
    /// UTC; `None` before the first attempt.
    pub last_attempt_at: Option<PrimitiveDateTime>,
    /// `None` when no answer came.
    pub response_status: Option<i32>,
    pub duration_ms: Option<i32>,
    /// `None` when the last attempt succeeded or none was made.
    pub error: Option<String>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
}

impl Entity for WebhookDeliveryEntity {}

/// A pending delivery the dispatcher claimed, with what sending it needs.
#[derive(Debug, Clone)]
pub struct ClaimedDelivery {
    pub endpoint_id: WebhookEndpointId,
    pub event_id: Uuid,
    pub payload: String,
    /// The attempts made before this one.
    pub attempts: i32,
    pub url: String,
    pub secret_encrypted: WebhookSecret,
}

/// Queue event `event_id` of type `event_type` for every enabled endpoint
/// subscribed to it, due at `now`. The number of deliveries queued.
#[derive(Debug)]
pub struct EnqueueWebhookDeliveries {
    pub event_id: Uuid,
    pub event_type: &'static str,
    pub payload: String,
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for EnqueueWebhookDeliveries {
    type Effect = (Read<WebhookEndpointEntity>, Write<WebhookDeliveryEntity>);
}

impl Execute<PgSource> for EnqueueWebhookDeliveries {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query_file!(
            "sql/enqueue_webhook_deliveries.sql",
            self.event_id,
            self.event_type,
            self.payload,
            self.now,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// Claim up to `limit` pending deliveries of enabled endpoints due at `now`,
/// earliest first, by moving their next attempt to `lease_until`. A claimed
/// delivery is not claimed again before the lease ends, so a dispatcher
/// that dies mid-attempt only delays it. Rows another dispatcher is
/// claiming are skipped.
#[derive(Debug, Clone, Copy)]
pub struct ClaimDueWebhookDeliveries {
    /// UTC.
    pub now: PrimitiveDateTime,
    /// UTC.
    pub lease_until: PrimitiveDateTime,
    pub limit: i64,
}

impl Query for ClaimDueWebhookDeliveries {
    type Effect = (Read<WebhookEndpointEntity>, Write<WebhookDeliveryEntity>);
}

impl Execute<PgSource> for ClaimDueWebhookDeliveries {
    type Output = Vec<ClaimedDelivery>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            ClaimedDelivery,
            "sql/claim_due_webhook_deliveries.sql",
            self.now,
            self.lease_until,
            self.limit,
        )
        .fetch_all(conn)
        .await
    }
}

/// Record an attempt of a pending delivery made at `at`, moving it to
/// `status`. The number of rows changed: 0 when it is no longer pending.
#[derive(Debug)]
pub struct RecordWebhookAttempt {
    pub endpoint_id: WebhookEndpointId,
    pub event_id: Uuid,
    pub status: DeliveryStatus,
    /// UTC; set exactly when `status` is pending.
    pub next_attempt_at: Option<PrimitiveDateTime>,
    /// UTC.
    pub at: PrimitiveDateTime,
    pub response_status: Option<i32>,
    pub duration_ms: i32,
    /// 1–500 characters; `None` when the attempt succeeded.
    pub error: Option<String>,
}

impl Query for RecordWebhookAttempt {
    type Effect = Write<WebhookDeliveryEntity>;
}

impl Execute<PgSource> for RecordWebhookAttempt {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"
            UPDATE "connection"."webhook_delivery"
            SET "status" = $3, "next_attempt_at" = $4, "attempts" = "attempts" + 1,
                "last_attempt_at" = $5, "response_status" = $6, "duration_ms" = $7, "error" = $8
            WHERE "endpoint_id" = $1 AND "event_id" = $2 AND "status" = 'pending'
            "#,
            self.endpoint_id as WebhookEndpointId,
            self.event_id,
            self.status as DeliveryStatus,
            self.next_attempt_at,
            self.at,
            self.response_status,
            self.duration_ms,
            self.error,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// Fail every pending delivery of endpoint `endpoint_id` with `error`, once
/// it was disabled. The number of deliveries failed.
#[derive(Debug, Clone, Copy)]
pub struct FailPendingWebhookDeliveries {
    pub endpoint_id: WebhookEndpointId,
    pub error: &'static str,
}

impl Query for FailPendingWebhookDeliveries {
    type Effect = Write<WebhookDeliveryEntity>;
}

impl Execute<PgSource> for FailPendingWebhookDeliveries {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"
            UPDATE "connection"."webhook_delivery"
            SET "status" = 'failed', "next_attempt_at" = NULL, "error" = $2
            WHERE "endpoint_id" = $1 AND "status" = 'pending'
            "#,
            self.endpoint_id as WebhookEndpointId,
            self.error,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// Log a test delivery: one attempt made at `at`, already final.
#[derive(Debug)]
pub struct InsertWebhookTestDelivery {
    pub endpoint_id: WebhookEndpointId,
    pub event_id: Uuid,
    pub event_type: &'static str,
    pub payload: String,
    /// [`Delivered`](DeliveryStatus::Delivered) or
    /// [`Failed`](DeliveryStatus::Failed).
    pub status: DeliveryStatus,
    /// UTC.
    pub at: PrimitiveDateTime,
    pub response_status: Option<i32>,
    pub duration_ms: i32,
    /// 1–500 characters; `None` when it was delivered.
    pub error: Option<String>,
}

impl Query for InsertWebhookTestDelivery {
    type Effect = Write<WebhookDeliveryEntity>;
}

impl Execute<PgSource> for InsertWebhookTestDelivery {
    type Output = WebhookDeliveryEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            WebhookDeliveryEntity,
            r#"
            INSERT INTO "connection"."webhook_delivery"
                ("endpoint_id", "event_id", "event_type", "payload", "status", "attempts",
                 "next_attempt_at", "last_attempt_at", "response_status", "duration_ms",
                 "error", "created_at")
            VALUES ($1, $2, $3, $4, $5, 1, NULL, $6, $7, $8, $9, $6)
            RETURNING
                "endpoint_id" AS "endpoint_id: WebhookEndpointId", "event_id", "event_type",
                "payload", "status" AS "status: DeliveryStatus", "attempts", "next_attempt_at",
                "last_attempt_at", "response_status", "duration_ms", "error", "created_at"
            "#,
            self.endpoint_id as WebhookEndpointId,
            self.event_id,
            self.event_type,
            self.payload,
            self.status as DeliveryStatus,
            self.at,
            self.response_status,
            self.duration_ms,
            self.error,
        )
        .fetch_one(conn)
        .await
    }
}

/// A page of endpoint `endpoint_id`'s deliveries with an event ID below
/// `before`, newest first.
#[derive(Debug, Clone, Copy)]
pub struct ListWebhookDeliveries {
    pub endpoint_id: WebhookEndpointId,
    pub before: Uuid,
    pub limit: i64,
}

impl Query for ListWebhookDeliveries {
    type Effect = Read<WebhookDeliveryEntity>;
}

impl Execute<PgSource> for ListWebhookDeliveries {
    type Output = Vec<WebhookDeliveryEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            WebhookDeliveryEntity,
            r#"
            SELECT
                "endpoint_id" AS "endpoint_id: WebhookEndpointId", "event_id", "event_type",
                "payload", "status" AS "status: DeliveryStatus", "attempts", "next_attempt_at",
                "last_attempt_at", "response_status", "duration_ms", "error", "created_at"
            FROM "connection"."webhook_delivery"
            WHERE "endpoint_id" = $1 AND "event_id" < $2
            ORDER BY "event_id" DESC
            LIMIT $3
            "#,
            self.endpoint_id as WebhookEndpointId,
            self.before,
            self.limit,
        )
        .fetch_all(conn)
        .await
    }
}

/// Delete the deliveries created before `before` that are no longer
/// pending. The number deleted.
#[derive(Debug, Clone, Copy)]
pub struct DeleteOldWebhookDeliveries {
    /// UTC.
    pub before: PrimitiveDateTime,
}

impl Query for DeleteOldWebhookDeliveries {
    type Effect = Write<WebhookDeliveryEntity>;
}

impl Execute<PgSource> for DeleteOldWebhookDeliveries {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"
            DELETE FROM "connection"."webhook_delivery"
            WHERE "status" <> 'pending' AND "created_at" < $1
            "#,
            self.before,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}
