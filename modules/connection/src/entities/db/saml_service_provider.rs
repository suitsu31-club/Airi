//! The `connection.saml_service_provider` table: the SAML 2.0 service
//! provider of an application whose protocol is `saml`. Deleted with its
//! application.

use crate::entities::db::application::ApplicationId;
use sqlx::PgConnection;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

text_enum! {
    /// What the `NameID` of an assertion holds.
    pub enum NameIdFormat ("SAML NameID format") {
        /// A stable opaque ID of the member.
        Persistent = "persistent",
        /// The member's primary email address.
        EmailAddress = "email_address",
        /// A new ID at every sign-on.
        Transient = "transient",
    }
}

/// A row of `connection.saml_service_provider`.
///
/// `entity_id` has 1–1024 characters and belongs to this application only;
/// `acs_urls` holds 1–20 entries; `sp_certificate` has 1–16384 bytes.
#[derive(Debug, Clone)]
pub struct SamlServiceProviderEntity {
    pub application_id: ApplicationId,
    /// The SP's entityID.
    pub entity_id: String,
    /// HTTP-POST assertion consumer service URLs; the first is the default.
    pub acs_urls: Vec<String>,
    pub name_id_format: NameIdFormat,
    /// DER of the SP's signing certificate; `None`: none given.
    pub sp_certificate: Option<Vec<u8>>,
}

impl Entity for SamlServiceProviderEntity {}

/// Add the service provider of an application. Fails with a unique
/// violation if another application has its entity ID, and with a foreign
/// key violation unless the application exists and speaks `saml`.
#[derive(Debug)]
pub struct InsertSamlServiceProvider {
    pub provider: SamlServiceProviderEntity,
}

impl Query for InsertSamlServiceProvider {
    type Effect = Write<SamlServiceProviderEntity>;
}

impl Execute<PgSource> for InsertSamlServiceProvider {
    type Output = SamlServiceProviderEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let provider = self.provider;
        sqlx::query_as!(
            SamlServiceProviderEntity,
            r#"
            INSERT INTO "connection"."saml_service_provider"
                ("application_id", "entity_id", "acs_urls", "name_id_format", "sp_certificate")
            VALUES ($1, $2, $3, $4, $5)
            RETURNING
                "application_id" AS "application_id: ApplicationId", "entity_id", "acs_urls",
                "name_id_format" AS "name_id_format: NameIdFormat", "sp_certificate"
            "#,
            provider.application_id as ApplicationId,
            provider.entity_id,
            &provider.acs_urls,
            provider.name_id_format as NameIdFormat,
            provider.sp_certificate,
        )
        .fetch_one(conn)
        .await
    }
}

/// The service provider of application `application_id`, if any.
#[derive(Debug, Clone, Copy)]
pub struct FindSamlServiceProvider {
    pub application_id: ApplicationId,
}

impl Query for FindSamlServiceProvider {
    type Effect = Read<SamlServiceProviderEntity>;
}

impl Execute<PgSource> for FindSamlServiceProvider {
    type Output = Option<SamlServiceProviderEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            SamlServiceProviderEntity,
            r#"
            SELECT
                "application_id" AS "application_id: ApplicationId", "entity_id", "acs_urls",
                "name_id_format" AS "name_id_format: NameIdFormat", "sp_certificate"
            FROM "connection"."saml_service_provider"
            WHERE "application_id" = $1
            "#,
            self.application_id as ApplicationId,
        )
        .fetch_optional(conn)
        .await
    }
}

/// The service providers of the listed applications, in no particular
/// order.
#[derive(Debug, Clone)]
pub struct SamlServiceProvidersOf {
    pub application_ids: Vec<Uuid>,
}

impl Query for SamlServiceProvidersOf {
    type Effect = Read<SamlServiceProviderEntity>;
}

impl Execute<PgSource> for SamlServiceProvidersOf {
    type Output = Vec<SamlServiceProviderEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            SamlServiceProviderEntity,
            r#"
            SELECT
                "application_id" AS "application_id: ApplicationId", "entity_id", "acs_urls",
                "name_id_format" AS "name_id_format: NameIdFormat", "sp_certificate"
            FROM "connection"."saml_service_provider"
            WHERE "application_id" = ANY($1)
            "#,
            &self.application_ids,
        )
        .fetch_all(conn)
        .await
    }
}

/// Replace every setting of the service provider of application
/// `application_id`; `None` if there is none. Fails with a unique
/// violation if another application has the entity ID.
#[derive(Debug)]
pub struct UpdateSamlServiceProvider {
    pub application_id: ApplicationId,
    pub entity_id: String,
    pub acs_urls: Vec<String>,
    pub name_id_format: NameIdFormat,
    pub sp_certificate: Option<Vec<u8>>,
}

impl Query for UpdateSamlServiceProvider {
    type Effect = Write<SamlServiceProviderEntity>;
}

impl Execute<PgSource> for UpdateSamlServiceProvider {
    type Output = Option<SamlServiceProviderEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            SamlServiceProviderEntity,
            r#"
            UPDATE "connection"."saml_service_provider"
            SET "entity_id" = $2, "acs_urls" = $3, "name_id_format" = $4, "sp_certificate" = $5
            WHERE "application_id" = $1
            RETURNING
                "application_id" AS "application_id: ApplicationId", "entity_id", "acs_urls",
                "name_id_format" AS "name_id_format: NameIdFormat", "sp_certificate"
            "#,
            self.application_id as ApplicationId,
            self.entity_id,
            &self.acs_urls,
            self.name_id_format as NameIdFormat,
            self.sp_certificate,
        )
        .fetch_optional(conn)
        .await
    }
}
