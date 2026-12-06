//! The `connection.session_application` table: the applications that
//! redeemed a code bound to an `auth` session. Each is sent a back-channel
//! logout token when the session ends; the row is deleted once that is done.

use crate::entities::db::application::ApplicationId;
use crate::entities::db::oidc_client::OidcClientEntity;
use sqlx::PgConnection;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// A row of `connection.session_application`. `session_id` has no foreign
/// key: the row outlives its session until the logout hook is done with it.
#[derive(Debug, Clone)]
pub struct SessionApplicationEntity {
    pub session_id: Uuid,
    pub application_id: ApplicationId,
    /// UTC.
    pub created_at: PrimitiveDateTime,
}

impl Entity for SessionApplicationEntity {}

/// Record that `application_id` signed in through session `session_id`;
/// nothing if it already did. Fails with a foreign key violation if the
/// application doesn't exist.
#[derive(Debug, Clone, Copy)]
pub struct InsertSessionApplication {
    pub session_id: Uuid,
    pub application_id: ApplicationId,
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for InsertSessionApplication {
    type Effect = Write<SessionApplicationEntity>;
}

impl Execute<PgSource> for InsertSessionApplication {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query!(
            r#"
            INSERT INTO "connection"."session_application" ("session_id", "application_id", "created_at")
            VALUES ($1, $2, $3)
            ON CONFLICT DO NOTHING
            "#,
            self.session_id,
            self.application_id as ApplicationId,
            self.now,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

/// An application a session signed in to, with where its logout tokens go.
#[derive(Debug, Clone)]
pub struct LogoutTarget {
    pub application_id: ApplicationId,
    /// `None` when the application takes no back-channel logout (or is no
    /// longer an OIDC client).
    pub backchannel_logout_uri: Option<String>,
}

/// The applications session `session_id` signed in to, by application ID.
#[derive(Debug, Clone, Copy)]
pub struct SessionLogoutTargets {
    pub session_id: Uuid,
}

impl Query for SessionLogoutTargets {
    type Effect = (Read<SessionApplicationEntity>, Read<OidcClientEntity>);
}

impl Execute<PgSource> for SessionLogoutTargets {
    type Output = Vec<LogoutTarget>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            LogoutTarget,
            "sql/session_logout_targets.sql",
            self.session_id
        )
        .fetch_all(conn)
        .await
    }
}

/// Forget that `application_id` signed in through session `session_id`.
#[derive(Debug, Clone, Copy)]
pub struct DeleteSessionApplication {
    pub session_id: Uuid,
    pub application_id: ApplicationId,
}

impl Query for DeleteSessionApplication {
    type Effect = Write<SessionApplicationEntity>;
}

impl Execute<PgSource> for DeleteSessionApplication {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query!(
            r#"
            DELETE FROM "connection"."session_application"
            WHERE "session_id" = $1 AND "application_id" = $2
            "#,
            self.session_id,
            self.application_id as ApplicationId,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}
