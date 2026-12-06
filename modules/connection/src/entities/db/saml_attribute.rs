//! The `connection.saml_attribute` table: the attributes released to a SAML
//! service provider. Deleted with its service provider.

use crate::entities::db::application::ApplicationId;
use sqlx::PgConnection;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

text_enum! {
    /// How an attribute's name is to be read (its `NameFormat`).
    pub enum AttributeNameFormat ("SAML attribute name format") {
        /// `urn:oasis:names:tc:SAML:2.0:attrname-format:unspecified`.
        Unspecified = "unspecified",
        /// `urn:oasis:names:tc:SAML:2.0:attrname-format:uri`.
        Uri = "uri",
        /// `urn:oasis:names:tc:SAML:2.0:attrname-format:basic`.
        Basic = "basic",
    }
}

text_enum! {
    /// The OIDC claim whose value an attribute carries.
    pub enum ClaimSource ("SAML attribute source") {
        Sub = "sub",
        Name = "name",
        PreferredUsername = "preferred_username",
        Email = "email",
        EmailVerified = "email_verified",
        Locale = "locale",
        Groups = "groups",
        Roles = "roles",
    }
}

/// A row of `connection.saml_attribute`. `name` has 1–255 characters and is
/// distinct within the application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SamlAttributeEntity {
    pub application_id: ApplicationId,
    pub name: String,
    pub name_format: AttributeNameFormat,
    pub source: ClaimSource,
}

impl Entity for SamlAttributeEntity {}

/// Release `attribute`. Fails with a unique violation if the application
/// has an attribute of that name.
#[derive(Debug)]
pub struct InsertSamlAttribute {
    pub attribute: SamlAttributeEntity,
}

impl Query for InsertSamlAttribute {
    type Effect = Write<SamlAttributeEntity>;
}

impl Execute<PgSource> for InsertSamlAttribute {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let attribute = self.attribute;
        sqlx::query!(
            r#"
            INSERT INTO "connection"."saml_attribute"
                ("application_id", "name", "name_format", "source")
            VALUES ($1, $2, $3, $4)
            "#,
            attribute.application_id as ApplicationId,
            attribute.name,
            attribute.name_format as AttributeNameFormat,
            attribute.source as ClaimSource,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

/// Stop releasing every attribute of application `application_id`.
#[derive(Debug, Clone, Copy)]
pub struct DeleteSamlAttributesOf {
    pub application_id: ApplicationId,
}

impl Query for DeleteSamlAttributesOf {
    type Effect = Write<SamlAttributeEntity>;
}

impl Execute<PgSource> for DeleteSamlAttributesOf {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query!(
            r#"DELETE FROM "connection"."saml_attribute" WHERE "application_id" = $1"#,
            self.application_id as ApplicationId,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

/// The attributes of the listed applications, sorted by application, then
/// by name.
#[derive(Debug, Clone)]
pub struct SamlAttributesOf {
    pub application_ids: Vec<Uuid>,
}

impl Query for SamlAttributesOf {
    type Effect = Read<SamlAttributeEntity>;
}

impl Execute<PgSource> for SamlAttributesOf {
    type Output = Vec<SamlAttributeEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            SamlAttributeEntity,
            r#"
            SELECT
                "application_id" AS "application_id: ApplicationId", "name",
                "name_format" AS "name_format: AttributeNameFormat",
                "source" AS "source: ClaimSource"
            FROM "connection"."saml_attribute"
            WHERE "application_id" = ANY($1)
            ORDER BY "application_id", "name"
            "#,
            &self.application_ids,
        )
        .fetch_all(conn)
        .await
    }
}
