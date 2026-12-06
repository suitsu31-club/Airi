//! The `connection.application` table: the applications members sign in
//! to. Deleting a row deletes its protocol settings and secrets.

use sqlx::PgConnection;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// An application's ID: also its OIDC `client_id` and its access rule's
/// resource ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct ApplicationId(pub Uuid);

impl ApplicationId {
    /// A fresh, time-ordered ID.
    pub fn generate() -> Self {
        Self(Uuid::now_v7())
    }
}

text_enum! {
    /// The protocol an application speaks.
    pub enum Protocol ("application protocol") {
        Oidc = "oidc",
        /// A reverse proxy asks the forward-auth endpoint about each
        /// request to the application's hosts.
        Proxy = "proxy",
        /// A SAML 2.0 service provider.
        Saml = "saml",
    }
}

/// A row of `connection.application`. `name` has 1–100 characters; the
/// URLs at most 2048.
#[derive(Debug, Clone)]
pub struct ApplicationEntity {
    pub id: ApplicationId,
    pub name: String,
    /// `None`: no icon.
    pub icon_url: Option<String>,
    /// `None`: not launched from a portal.
    pub launch_url: Option<String>,
    pub protocol: Protocol,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC.
    pub updated_at: PrimitiveDateTime,
}

impl Entity for ApplicationEntity {}

/// Add an application speaking `protocol`, created at `now`.
#[derive(Debug)]
pub struct InsertApplication {
    pub id: ApplicationId,
    pub name: String,
    pub icon_url: Option<String>,
    pub launch_url: Option<String>,
    pub protocol: Protocol,
    pub now: PrimitiveDateTime,
}

impl Query for InsertApplication {
    type Effect = Write<ApplicationEntity>;
}

impl Execute<PgSource> for InsertApplication {
    type Output = ApplicationEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            ApplicationEntity,
            r#"
            INSERT INTO "connection"."application"
                ("id", "name", "icon_url", "launch_url", "protocol", "created_at", "updated_at")
            VALUES ($1, $2, $3, $4, $5, $6, $6)
            RETURNING
                "id" AS "id: ApplicationId", "name", "icon_url", "launch_url",
                "protocol" AS "protocol: Protocol", "created_at", "updated_at"
            "#,
            self.id as ApplicationId,
            self.name,
            self.icon_url,
            self.launch_url,
            self.protocol as Protocol,
            self.now,
        )
        .fetch_one(conn)
        .await
    }
}

/// The application `id`, if any.
#[derive(Debug, Clone, Copy)]
pub struct FindApplication {
    pub id: ApplicationId,
}

impl Query for FindApplication {
    type Effect = Read<ApplicationEntity>;
}

impl Execute<PgSource> for FindApplication {
    type Output = Option<ApplicationEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            ApplicationEntity,
            r#"
            SELECT
                "id" AS "id: ApplicationId", "name", "icon_url", "launch_url",
                "protocol" AS "protocol: Protocol", "created_at", "updated_at"
            FROM "connection"."application"
            WHERE "id" = $1
            "#,
            self.id as ApplicationId,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Every application, oldest first.
#[derive(Debug, Clone, Copy)]
pub struct ListApplications;

impl Query for ListApplications {
    type Effect = Read<ApplicationEntity>;
}

impl Execute<PgSource> for ListApplications {
    type Output = Vec<ApplicationEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            ApplicationEntity,
            r#"
            SELECT
                "id" AS "id: ApplicationId", "name", "icon_url", "launch_url",
                "protocol" AS "protocol: Protocol", "created_at", "updated_at"
            FROM "connection"."application"
            ORDER BY "created_at"
            "#,
        )
        .fetch_all(conn)
        .await
    }
}

/// Replace the name and URLs of application `id`; `None` if there is none.
#[derive(Debug)]
pub struct UpdateApplication {
    pub id: ApplicationId,
    pub name: String,
    pub icon_url: Option<String>,
    pub launch_url: Option<String>,
    pub now: PrimitiveDateTime,
}

impl Query for UpdateApplication {
    type Effect = Write<ApplicationEntity>;
}

impl Execute<PgSource> for UpdateApplication {
    type Output = Option<ApplicationEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            ApplicationEntity,
            r#"
            UPDATE "connection"."application"
            SET "name" = $2, "icon_url" = $3, "launch_url" = $4, "updated_at" = $5
            WHERE "id" = $1
            RETURNING
                "id" AS "id: ApplicationId", "name", "icon_url", "launch_url",
                "protocol" AS "protocol: Protocol", "created_at", "updated_at"
            "#,
            self.id as ApplicationId,
            self.name,
            self.icon_url,
            self.launch_url,
            self.now,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Delete application `id` with its protocol settings and secrets; whether
/// it existed.
#[derive(Debug, Clone, Copy)]
pub struct DeleteApplication {
    pub id: ApplicationId,
}

impl Query for DeleteApplication {
    type Effect = Write<ApplicationEntity>;
}

impl Execute<PgSource> for DeleteApplication {
    type Output = bool;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"DELETE FROM "connection"."application" WHERE "id" = $1"#,
            self.id as ApplicationId,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected() > 0)
    }
}
