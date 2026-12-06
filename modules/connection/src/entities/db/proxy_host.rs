//! The `connection.proxy_host` table: the hosts a reverse proxy protects for
//! an application whose protocol is `proxy`. Deleted with its application.

use crate::entities::db::application::ApplicationId;
use sqlx::PgConnection;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// A row of `connection.proxy_host`. `host` is lowercase, 1–261
/// characters, and belongs to this application only.
#[derive(Debug, Clone)]
pub struct ProxyHostEntity {
    /// As browsers send it in `Host` ([`crate::utils::proxy`]).
    pub host: String,
    pub application_id: ApplicationId,
}

impl Entity for ProxyHostEntity {}

/// Protect `host` for application `application_id`. Fails with a unique
/// violation if another application has it, and with a foreign key
/// violation unless the application exists and speaks `proxy`.
#[derive(Debug)]
pub struct InsertProxyHost {
    pub host: String,
    pub application_id: ApplicationId,
}

impl Query for InsertProxyHost {
    type Effect = Write<ProxyHostEntity>;
}

impl Execute<PgSource> for InsertProxyHost {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query!(
            r#"INSERT INTO "connection"."proxy_host" ("host", "application_id") VALUES ($1, $2)"#,
            self.host,
            self.application_id as ApplicationId,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

/// Stop protecting every host of application `application_id`.
#[derive(Debug, Clone, Copy)]
pub struct DeleteProxyHostsOf {
    pub application_id: ApplicationId,
}

impl Query for DeleteProxyHostsOf {
    type Effect = Write<ProxyHostEntity>;
}

impl Execute<PgSource> for DeleteProxyHostsOf {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query!(
            r#"DELETE FROM "connection"."proxy_host" WHERE "application_id" = $1"#,
            self.application_id as ApplicationId,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

/// The application protecting `host`, if any.
#[derive(Debug, Clone)]
pub struct FindProxyHost {
    pub host: String,
}

impl Query for FindProxyHost {
    type Effect = Read<ProxyHostEntity>;
}

impl Execute<PgSource> for FindProxyHost {
    type Output = Option<ApplicationId>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_scalar!(
            r#"
            SELECT "application_id" AS "application_id: ApplicationId"
            FROM "connection"."proxy_host"
            WHERE "host" = $1
            "#,
            self.host,
        )
        .fetch_optional(conn)
        .await
    }
}

/// The hosts of the listed applications, sorted by host.
#[derive(Debug, Clone)]
pub struct ProxyHostsOf {
    pub application_ids: Vec<Uuid>,
}

impl Query for ProxyHostsOf {
    type Effect = Read<ProxyHostEntity>;
}

impl Execute<PgSource> for ProxyHostsOf {
    type Output = Vec<ProxyHostEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            ProxyHostEntity,
            r#"
            SELECT "host", "application_id" AS "application_id: ApplicationId"
            FROM "connection"."proxy_host"
            WHERE "application_id" = ANY($1)
            ORDER BY "host"
            "#,
            &self.application_ids,
        )
        .fetch_all(conn)
        .await
    }
}
