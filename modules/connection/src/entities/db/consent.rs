//! The `connection.consent` table: the scopes a member consented to share
//! with an application. Deleted with the member or the application.

use crate::entities::db::application::ApplicationId;
use membership::entities::db::member::MemberId;
use sqlx::PgConnection;
use time::PrimitiveDateTime;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// A row of `connection.consent`, keyed by `(member_id, application_id)`.
#[derive(Debug, Clone)]
pub struct ConsentEntity {
    pub member_id: MemberId,
    pub application_id: ApplicationId,
    /// Sorted and deduplicated.
    pub scopes: Vec<String>,
    /// UTC. When the member last consented.
    pub granted_at: PrimitiveDateTime,
}

impl Entity for ConsentEntity {}

/// What `member_id` consented to share with `application_id`, if anything.
#[derive(Debug, Clone, Copy)]
pub struct FindConsent {
    pub member_id: MemberId,
    pub application_id: ApplicationId,
}

impl Query for FindConsent {
    type Effect = Read<ConsentEntity>;
}

impl Execute<PgSource> for FindConsent {
    type Output = Option<ConsentEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            ConsentEntity,
            r#"
            SELECT
                "member_id" AS "member_id: MemberId",
                "application_id" AS "application_id: ApplicationId", "scopes", "granted_at"
            FROM "connection"."consent"
            WHERE "member_id" = $1 AND "application_id" = $2
            "#,
            self.member_id as MemberId,
            self.application_id as ApplicationId,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Record that `member_id` consents to share `scopes` (sorted and
/// deduplicated, everything consented so far) with `application_id`, at
/// `now`, replacing what was recorded.
#[derive(Debug)]
pub struct UpsertConsent {
    pub member_id: MemberId,
    pub application_id: ApplicationId,
    pub scopes: Vec<String>,
    pub now: PrimitiveDateTime,
}

impl Query for UpsertConsent {
    type Effect = Write<ConsentEntity>;
}

impl Execute<PgSource> for UpsertConsent {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query!(
            r#"
            INSERT INTO "connection"."consent" ("member_id", "application_id", "scopes", "granted_at")
            VALUES ($1, $2, $3, $4)
            ON CONFLICT ("member_id", "application_id")
            DO UPDATE SET "scopes" = EXCLUDED."scopes", "granted_at" = EXCLUDED."granted_at"
            "#,
            self.member_id as MemberId,
            self.application_id as ApplicationId,
            &self.scopes,
            self.now,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}
