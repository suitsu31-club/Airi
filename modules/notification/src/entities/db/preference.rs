//! The `notification.preference` table: whether a recipient receives one
//! category of notices on one channel. Without a row, each kind of the
//! category goes out on its default channels.

use membership::entities::db::subject::{SubjectId, SubjectKind, subject_id, subject_kind};
use sqlx::PgConnection;
use time::PrimitiveDateTime;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// A row of `notification.preference`, unique on (`subject_id`,
/// `category`, `channel`).
#[derive(Debug, Clone)]
pub struct PreferenceEntity {
    pub subject_id: SubjectId,
    pub subject_kind: SubjectKind,
    /// `Category::as_str`.
    pub category: String,
    /// `Channel::KEY`.
    pub channel: String,
    pub enabled: bool,
    /// UTC.
    pub updated_at: PrimitiveDateTime,
}

impl Entity for PreferenceEntity {}

/// Every preference of `subject`, by category and channel.
#[derive(Debug, Clone, Copy)]
pub struct ListPreferences {
    pub subject: rebac::Subject,
}

impl Query for ListPreferences {
    type Effect = Read<PreferenceEntity>;
}

impl Execute<PgSource> for ListPreferences {
    type Output = Vec<PreferenceEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            PreferenceEntity,
            r#"
            SELECT
                "subject_id" AS "subject_id: SubjectId",
                "subject_kind" AS "subject_kind: SubjectKind",
                "category",
                "channel",
                "enabled",
                "updated_at"
            FROM "notification"."preference"
            WHERE "subject_id" = $1
            ORDER BY "category", "channel"
            "#,
            subject_id(self.subject) as SubjectId,
        )
        .fetch_all(conn)
        .await
    }
}

/// The preferences of `subject` for one category, one per channel.
#[derive(Debug, Clone, Copy)]
pub struct ListCategoryPreferences {
    pub subject: rebac::Subject,
    pub category: &'static str,
}

impl Query for ListCategoryPreferences {
    type Effect = Read<PreferenceEntity>;
}

impl Execute<PgSource> for ListCategoryPreferences {
    type Output = Vec<PreferenceEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            PreferenceEntity,
            r#"
            SELECT
                "subject_id" AS "subject_id: SubjectId",
                "subject_kind" AS "subject_kind: SubjectKind",
                "category",
                "channel",
                "enabled",
                "updated_at"
            FROM "notification"."preference"
            WHERE "subject_id" = $1 AND "category" = $2
            "#,
            subject_id(self.subject) as SubjectId,
            self.category,
        )
        .fetch_all(conn)
        .await
    }
}

/// Turn `channel` on or off for `category`, replacing an earlier choice.
#[derive(Debug, Clone, Copy)]
pub struct UpsertPreference {
    pub subject: rebac::Subject,
    pub category: &'static str,
    pub channel: &'static str,
    pub enabled: bool,
}

impl Query for UpsertPreference {
    type Effect = Write<PreferenceEntity>;
}

impl Execute<PgSource> for UpsertPreference {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file!(
            "sql/upsert_preference.sql",
            subject_id(self.subject) as SubjectId,
            subject_kind(self.subject) as SubjectKind,
            self.category,
            self.channel,
            self.enabled,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

/// Forget the choice for `channel` and `category`: each kind's default
/// channels apply again. Outputs whether there was one.
#[derive(Debug, Clone, Copy)]
pub struct DeletePreference {
    pub subject: rebac::Subject,
    pub category: &'static str,
    pub channel: &'static str,
}

impl Query for DeletePreference {
    type Effect = Write<PreferenceEntity>;
}

impl Execute<PgSource> for DeletePreference {
    type Output = bool;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let result = sqlx::query!(
            r#"
            DELETE FROM "notification"."preference"
            WHERE "subject_id" = $1 AND "category" = $2 AND "channel" = $3
            "#,
            subject_id(self.subject) as SubjectId,
            self.category,
            self.channel,
        )
        .execute(conn)
        .await?;
        Ok(result.rows_affected() > 0)
    }
}
