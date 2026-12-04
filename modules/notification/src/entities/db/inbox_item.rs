//! The `notification.inbox_item` table: the in-app inbox. One item per
//! delivery on the inbox channel, read by its recipient.

use crate::entities::db::delivery::DeliveryId;
use membership::entities::db::subject::{SubjectId, SubjectKind, subject_id, subject_kind};
use sqlx::PgConnection;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// A row of `notification.inbox_item`. `delivery_id` is unique.
#[derive(Debug, Clone)]
pub struct InboxItemEntity {
    /// UUID v7: the inbox lists newest first by ID.
    pub id: Uuid,
    pub delivery_id: DeliveryId,
    pub subject_id: SubjectId,
    pub subject_kind: SubjectKind,
    /// `NotificationKind::KEY`.
    pub kind: String,
    /// Plain text.
    pub title: String,
    /// Plain text.
    pub body: String,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC. `None` while unread.
    pub read_at: Option<PrimitiveDateTime>,
}

impl Entity for InboxItemEntity {}

/// Store the item of a delivery, unless it is stored already. Outputs
/// whether this call stored it.
#[derive(Debug)]
pub struct InsertInboxItem {
    pub id: Uuid,
    pub delivery_id: DeliveryId,
    pub subject: rebac::Subject,
    pub kind: &'static str,
    pub title: String,
    pub body: String,
}

impl Query for InsertInboxItem {
    type Effect = Write<InboxItemEntity>;
}

impl Execute<PgSource> for InsertInboxItem {
    type Output = bool;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let result = sqlx::query_file!(
            "sql/insert_inbox_item.sql",
            self.id,
            self.delivery_id as DeliveryId,
            subject_id(self.subject) as SubjectId,
            subject_kind(self.subject) as SubjectKind,
            self.kind,
            self.title,
            self.body,
        )
        .execute(conn)
        .await?;
        Ok(result.rows_affected() > 0)
    }
}

/// Up to `limit` items of `subject` with an ID below `before`, newest
/// first.
#[derive(Debug, Clone, Copy)]
pub struct ListInboxItems {
    pub subject: rebac::Subject,
    pub before: Uuid,
    pub limit: i64,
}

impl Query for ListInboxItems {
    type Effect = Read<InboxItemEntity>;
}

impl Execute<PgSource> for ListInboxItems {
    type Output = Vec<InboxItemEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            InboxItemEntity,
            r#"
            SELECT
                "id",
                "delivery_id" AS "delivery_id: DeliveryId",
                "subject_id" AS "subject_id: SubjectId",
                "subject_kind" AS "subject_kind: SubjectKind",
                "kind",
                "title",
                "body",
                "created_at",
                "read_at"
            FROM "notification"."inbox_item"
            WHERE "subject_id" = $1 AND "id" < $2
            ORDER BY "id" DESC LIMIT $3
            "#,
            subject_id(self.subject) as SubjectId,
            self.before,
            self.limit,
        )
        .fetch_all(conn)
        .await
    }
}

/// How many items of `subject` are unread.
#[derive(Debug, Clone, Copy)]
pub struct CountUnreadInboxItems {
    pub subject: rebac::Subject,
}

impl Query for CountUnreadInboxItems {
    type Effect = Read<InboxItemEntity>;
}

impl Execute<PgSource> for CountUnreadInboxItems {
    type Output = i64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_scalar!(
            r#"
            SELECT count(*) AS "count!" FROM "notification"."inbox_item"
            WHERE "subject_id" = $1 AND "read_at" IS NULL
            "#,
            subject_id(self.subject) as SubjectId,
        )
        .fetch_one(conn)
        .await
    }
}

/// Mark the item `id` of `subject` read, keeping the time of an earlier
/// read. Outputs whether `subject` has such an item.
#[derive(Debug, Clone, Copy)]
pub struct MarkInboxItemRead {
    pub id: Uuid,
    pub subject: rebac::Subject,
}

impl Query for MarkInboxItemRead {
    type Effect = Write<InboxItemEntity>;
}

impl Execute<PgSource> for MarkInboxItemRead {
    type Output = bool;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let result = sqlx::query!(
            r#"
            UPDATE "notification"."inbox_item"
            SET "read_at" = coalesce("read_at", now() AT TIME ZONE 'UTC')
            WHERE "id" = $1 AND "subject_id" = $2
            "#,
            self.id,
            subject_id(self.subject) as SubjectId,
        )
        .execute(conn)
        .await?;
        Ok(result.rows_affected() > 0)
    }
}

/// Mark every unread item of `subject` read. Outputs how many were unread.
#[derive(Debug, Clone, Copy)]
pub struct MarkAllInboxItemsRead {
    pub subject: rebac::Subject,
}

impl Query for MarkAllInboxItemsRead {
    type Effect = Write<InboxItemEntity>;
}

impl Execute<PgSource> for MarkAllInboxItemsRead {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let result = sqlx::query!(
            r#"
            UPDATE "notification"."inbox_item" SET "read_at" = (now() AT TIME ZONE 'UTC')
            WHERE "subject_id" = $1 AND "read_at" IS NULL
            "#,
            subject_id(self.subject) as SubjectId,
        )
        .execute(conn)
        .await?;
        Ok(result.rows_affected())
    }
}

/// Delete the items created before `created_before` (UTC), read or not.
/// Outputs how many were deleted.
#[derive(Debug, Clone, Copy)]
pub struct DeleteInboxItemsBefore {
    pub created_before: PrimitiveDateTime,
}

impl Query for DeleteInboxItemsBefore {
    type Effect = Write<InboxItemEntity>;
}

impl Execute<PgSource> for DeleteInboxItemsBefore {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let result = sqlx::query!(
            r#"DELETE FROM "notification"."inbox_item" WHERE "created_at" < $1"#,
            self.created_before,
        )
        .execute(conn)
        .await?;
        Ok(result.rows_affected())
    }
}
