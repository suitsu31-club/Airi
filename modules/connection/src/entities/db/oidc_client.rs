//! The `connection.oidc_client` table: the OIDC settings of an application
//! whose protocol is `oidc`. Deleted with its application.

use crate::entities::db::application::ApplicationId;
use sqlx::PgConnection;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

text_enum! {
    /// Whether a client can keep a secret (RFC 6749 §2.1).
    pub enum ClientType ("OIDC client type") {
        /// Authenticates with a client secret.
        Confidential = "confidential",
        /// A native or browser app, which cannot keep a secret.
        Public = "public",
    }
}

text_enum! {
    /// Whether members are asked to consent to the scopes a client requests.
    pub enum ConsentPolicy ("OIDC consent policy") {
        /// Members consent to every scope they have not consented to yet.
        Explicit = "explicit",
        /// An application of the organization itself: consent is skipped.
        FirstParty = "first_party",
    }
}

/// A row of `connection.oidc_client`.
///
/// `redirect_uris` holds 1–20 entries and `post_logout_redirect_uris` at
/// most 20; `allowed_scopes` includes `openid`; every lifetime is positive.
#[derive(Debug, Clone)]
pub struct OidcClientEntity {
    pub application_id: ApplicationId,
    pub client_type: ClientType,
    /// Compared byte for byte with a request's `redirect_uri`.
    pub redirect_uris: Vec<String>,
    pub post_logout_redirect_uris: Vec<String>,
    pub allowed_scopes: Vec<String>,
    pub access_token_lifetime_secs: i32,
    pub id_token_lifetime_secs: i32,
    pub refresh_token_lifetime_secs: i32,
    pub consent_policy: ConsentPolicy,
}

impl Entity for OidcClientEntity {}

/// Add the OIDC client of application `application_id`. Fails with a
/// foreign key violation if the application doesn't exist.
#[derive(Debug)]
pub struct InsertOidcClient {
    pub client: OidcClientEntity,
}

impl Query for InsertOidcClient {
    type Effect = Write<OidcClientEntity>;
}

impl Execute<PgSource> for InsertOidcClient {
    type Output = OidcClientEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let client = self.client;
        sqlx::query_as!(
            OidcClientEntity,
            r#"
            INSERT INTO "connection"."oidc_client"
                ("application_id", "client_type", "redirect_uris", "post_logout_redirect_uris",
                 "allowed_scopes", "access_token_lifetime_secs", "id_token_lifetime_secs",
                 "refresh_token_lifetime_secs", "consent_policy")
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
            RETURNING
                "application_id" AS "application_id: ApplicationId",
                "client_type" AS "client_type: ClientType", "redirect_uris",
                "post_logout_redirect_uris", "allowed_scopes", "access_token_lifetime_secs",
                "id_token_lifetime_secs", "refresh_token_lifetime_secs",
                "consent_policy" AS "consent_policy: ConsentPolicy"
            "#,
            client.application_id as ApplicationId,
            client.client_type as ClientType,
            &client.redirect_uris,
            &client.post_logout_redirect_uris,
            &client.allowed_scopes,
            client.access_token_lifetime_secs,
            client.id_token_lifetime_secs,
            client.refresh_token_lifetime_secs,
            client.consent_policy as ConsentPolicy,
        )
        .fetch_one(conn)
        .await
    }
}

/// The OIDC client of application `application_id`, if any.
#[derive(Debug, Clone, Copy)]
pub struct FindOidcClient {
    pub application_id: ApplicationId,
}

impl Query for FindOidcClient {
    type Effect = Read<OidcClientEntity>;
}

impl Execute<PgSource> for FindOidcClient {
    type Output = Option<OidcClientEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            OidcClientEntity,
            r#"
            SELECT
                "application_id" AS "application_id: ApplicationId",
                "client_type" AS "client_type: ClientType", "redirect_uris",
                "post_logout_redirect_uris", "allowed_scopes", "access_token_lifetime_secs",
                "id_token_lifetime_secs", "refresh_token_lifetime_secs",
                "consent_policy" AS "consent_policy: ConsentPolicy"
            FROM "connection"."oidc_client"
            WHERE "application_id" = $1
            "#,
            self.application_id as ApplicationId,
        )
        .fetch_optional(conn)
        .await
    }
}

/// The OIDC clients of the listed applications, in no particular order.
#[derive(Debug, Clone)]
pub struct OidcClientsOf {
    pub application_ids: Vec<Uuid>,
}

impl Query for OidcClientsOf {
    type Effect = Read<OidcClientEntity>;
}

impl Execute<PgSource> for OidcClientsOf {
    type Output = Vec<OidcClientEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            OidcClientEntity,
            r#"
            SELECT
                "application_id" AS "application_id: ApplicationId",
                "client_type" AS "client_type: ClientType", "redirect_uris",
                "post_logout_redirect_uris", "allowed_scopes", "access_token_lifetime_secs",
                "id_token_lifetime_secs", "refresh_token_lifetime_secs",
                "consent_policy" AS "consent_policy: ConsentPolicy"
            FROM "connection"."oidc_client"
            WHERE "application_id" = ANY($1)
            "#,
            &self.application_ids,
        )
        .fetch_all(conn)
        .await
    }
}

/// Replace every setting of the OIDC client of application
/// `application_id` but its type; `None` if there is none.
#[derive(Debug)]
pub struct UpdateOidcClient {
    pub application_id: ApplicationId,
    pub redirect_uris: Vec<String>,
    pub post_logout_redirect_uris: Vec<String>,
    pub allowed_scopes: Vec<String>,
    pub access_token_lifetime_secs: i32,
    pub id_token_lifetime_secs: i32,
    pub refresh_token_lifetime_secs: i32,
    pub consent_policy: ConsentPolicy,
}

impl Query for UpdateOidcClient {
    type Effect = Write<OidcClientEntity>;
}

impl Execute<PgSource> for UpdateOidcClient {
    type Output = Option<OidcClientEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            OidcClientEntity,
            r#"
            UPDATE "connection"."oidc_client"
            SET "redirect_uris" = $2, "post_logout_redirect_uris" = $3, "allowed_scopes" = $4,
                "access_token_lifetime_secs" = $5, "id_token_lifetime_secs" = $6,
                "refresh_token_lifetime_secs" = $7, "consent_policy" = $8
            WHERE "application_id" = $1
            RETURNING
                "application_id" AS "application_id: ApplicationId",
                "client_type" AS "client_type: ClientType", "redirect_uris",
                "post_logout_redirect_uris", "allowed_scopes", "access_token_lifetime_secs",
                "id_token_lifetime_secs", "refresh_token_lifetime_secs",
                "consent_policy" AS "consent_policy: ConsentPolicy"
            "#,
            self.application_id as ApplicationId,
            &self.redirect_uris,
            &self.post_logout_redirect_uris,
            &self.allowed_scopes,
            self.access_token_lifetime_secs,
            self.id_token_lifetime_secs,
            self.refresh_token_lifetime_secs,
            self.consent_policy as ConsentPolicy,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Lock the OIDC client of application `application_id` for the rest of
/// the transaction; `None` if there is none.
#[derive(Debug, Clone, Copy)]
pub struct LockOidcClient {
    pub application_id: ApplicationId,
}

impl Query for LockOidcClient {
    type Effect = Write<OidcClientEntity>;
}

impl Execute<PgSource> for LockOidcClient {
    type Output = Option<OidcClientEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            OidcClientEntity,
            r#"
            SELECT
                "application_id" AS "application_id: ApplicationId",
                "client_type" AS "client_type: ClientType", "redirect_uris",
                "post_logout_redirect_uris", "allowed_scopes", "access_token_lifetime_secs",
                "id_token_lifetime_secs", "refresh_token_lifetime_secs",
                "consent_policy" AS "consent_policy: ConsentPolicy"
            FROM "connection"."oidc_client"
            WHERE "application_id" = $1
            FOR UPDATE
            "#,
            self.application_id as ApplicationId,
        )
        .fetch_optional(conn)
        .await
    }
}
