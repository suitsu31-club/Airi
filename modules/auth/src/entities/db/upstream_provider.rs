//! The `auth.upstream_provider` table: the upstream identity providers
//! (OAuth 2.0, OpenID Connect) members sign in through. A row is deleted
//! only once no identity is linked through it.
//!
//! The client secret is stored encrypted and bound to the provider's ID
//! ([`UpstreamProviderId::client_secret_associated_data`]), so a ciphertext
//! copied into another row fails to decrypt.

use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::postgres::{PgArgumentBuffer, PgTypeInfo, PgValueRef};
use sqlx::{Decode, Encode, PgConnection, Postgres, Type};
use time::PrimitiveDateTime;
use type_safe_data::encryption::{DefaultSymmetricEncryption, EncryptedString};
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// An encrypted client secret.
pub type ClientSecret = EncryptedString<DefaultSymmetricEncryption>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct UpstreamProviderId(pub Uuid);

impl UpstreamProviderId {
    /// A fresh, time-ordered ID. Generate it before encrypting the new
    /// provider's client secret.
    pub fn generate() -> Self {
        Self(Uuid::now_v7())
    }

    /// Associated data of this provider's encrypted client secret.
    pub fn client_secret_associated_data(self) -> Vec<u8> {
        [
            b"auth.upstream_provider.client_secret:".as_slice(),
            self.0.as_bytes(),
        ]
        .concat()
    }
}

/// What a provider speaks, and where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UpstreamKind {
    /// Any OpenID provider, found by its issuer.
    Oidc,
    /// OpenID Connect at `https://accounts.google.com`.
    Google,
    /// OAuth 2.0 and the GitHub REST API.
    Github,
    /// OAuth 2.0 and the Discord API.
    Discord,
}

impl UpstreamKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Oidc => "oidc",
            Self::Google => "google",
            Self::Github => "github",
            Self::Discord => "discord",
        }
    }
}

impl Type<Postgres> for UpstreamKind {
    fn type_info() -> PgTypeInfo {
        <&str as Type<Postgres>>::type_info()
    }

    fn compatible(ty: &PgTypeInfo) -> bool {
        <&str as Type<Postgres>>::compatible(ty)
    }
}

impl Encode<'_, Postgres> for UpstreamKind {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        <&str as Encode<Postgres>>::encode(self.as_str(), buf)
    }
}

impl<'r> Decode<'r, Postgres> for UpstreamKind {
    fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
        match <&str as Decode<Postgres>>::decode(value)? {
            "oidc" => Ok(Self::Oidc),
            "google" => Ok(Self::Google),
            "github" => Ok(Self::Github),
            "discord" => Ok(Self::Discord),
            other => Err(format!("unknown upstream_provider.kind {other:?}").into()),
        }
    }
}

/// A row of `auth.upstream_provider`. `issuer` is set exactly when `kind`
/// is [`UpstreamKind::Oidc`]; `display_name` has 1–64 characters.
#[derive(Debug, Clone)]
pub struct UpstreamProviderEntity {
    pub id: UpstreamProviderId,
    pub kind: UpstreamKind,
    pub display_name: String,
    pub issuer: Option<String>,
    pub client_id: String,
    pub client_secret_encrypted: ClientSecret,
    pub link_by_verified_email: bool,
    pub enabled: bool,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC.
    pub updated_at: PrimitiveDateTime,
}

impl Entity for UpstreamProviderEntity {}

/// Add a provider at `at`.
#[derive(Debug)]
pub struct InsertUpstreamProvider {
    /// From [`UpstreamProviderId::generate`], the ID `client_secret` is bound
    /// to.
    pub id: UpstreamProviderId,
    pub kind: UpstreamKind,
    pub display_name: String,
    pub issuer: Option<String>,
    pub client_id: String,
    pub client_secret: ClientSecret,
    pub link_by_verified_email: bool,
    pub enabled: bool,
    pub at: PrimitiveDateTime,
}

impl Query for InsertUpstreamProvider {
    type Effect = Write<UpstreamProviderEntity>;
}

impl Execute<PgSource> for InsertUpstreamProvider {
    type Output = UpstreamProviderEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            UpstreamProviderEntity,
            r#"
            INSERT INTO "auth"."upstream_provider"
                ("id", "kind", "display_name", "issuer", "client_id", "client_secret_encrypted",
                 "link_by_verified_email", "enabled", "created_at", "updated_at")
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $9)
            RETURNING
                "id" AS "id: UpstreamProviderId", "kind" AS "kind: UpstreamKind",
                "display_name", "issuer", "client_id",
                "client_secret_encrypted" AS "client_secret_encrypted: ClientSecret",
                "link_by_verified_email", "enabled", "created_at", "updated_at"
            "#,
            self.id as UpstreamProviderId,
            self.kind as UpstreamKind,
            self.display_name,
            self.issuer,
            self.client_id,
            self.client_secret as ClientSecret,
            self.link_by_verified_email,
            self.enabled,
            self.at,
        )
        .fetch_one(conn)
        .await
    }
}

/// Change provider `id` at `at`: its settings, and its client secret unless
/// `client_secret` is `None`. Its kind and issuer stay. The changed row, or
/// `None` if there is no such provider.
#[derive(Debug)]
pub struct UpdateUpstreamProvider {
    pub id: UpstreamProviderId,
    pub display_name: String,
    pub client_id: String,
    pub client_secret: Option<ClientSecret>,
    pub link_by_verified_email: bool,
    pub enabled: bool,
    pub at: PrimitiveDateTime,
}

impl Query for UpdateUpstreamProvider {
    type Effect = Write<UpstreamProviderEntity>;
}

impl Execute<PgSource> for UpdateUpstreamProvider {
    type Output = Option<UpstreamProviderEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            UpstreamProviderEntity,
            r#"
            UPDATE "auth"."upstream_provider"
            SET "display_name" = $2, "client_id" = $3,
                "client_secret_encrypted" = coalesce($4, "client_secret_encrypted"),
                "link_by_verified_email" = $5, "enabled" = $6, "updated_at" = $7
            WHERE "id" = $1
            RETURNING
                "id" AS "id: UpstreamProviderId", "kind" AS "kind: UpstreamKind",
                "display_name", "issuer", "client_id",
                "client_secret_encrypted" AS "client_secret_encrypted: ClientSecret",
                "link_by_verified_email", "enabled", "created_at", "updated_at"
            "#,
            self.id as UpstreamProviderId,
            self.display_name,
            self.client_id,
            self.client_secret as Option<ClientSecret>,
            self.link_by_verified_email,
            self.enabled,
            self.at,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Provider `id`.
#[derive(Debug, Clone, Copy)]
pub struct FindUpstreamProvider {
    pub id: UpstreamProviderId,
}

impl Query for FindUpstreamProvider {
    type Effect = Read<UpstreamProviderEntity>;
}

impl Execute<PgSource> for FindUpstreamProvider {
    type Output = Option<UpstreamProviderEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            UpstreamProviderEntity,
            r#"
            SELECT
                "id" AS "id: UpstreamProviderId", "kind" AS "kind: UpstreamKind",
                "display_name", "issuer", "client_id",
                "client_secret_encrypted" AS "client_secret_encrypted: ClientSecret",
                "link_by_verified_email", "enabled", "created_at", "updated_at"
            FROM "auth"."upstream_provider"
            WHERE "id" = $1
            "#,
            self.id as UpstreamProviderId,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Every provider, oldest first.
#[derive(Debug, Clone, Copy)]
pub struct ListUpstreamProviders;

impl Query for ListUpstreamProviders {
    type Effect = Read<UpstreamProviderEntity>;
}

impl Execute<PgSource> for ListUpstreamProviders {
    type Output = Vec<UpstreamProviderEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            UpstreamProviderEntity,
            r#"
            SELECT
                "id" AS "id: UpstreamProviderId", "kind" AS "kind: UpstreamKind",
                "display_name", "issuer", "client_id",
                "client_secret_encrypted" AS "client_secret_encrypted: ClientSecret",
                "link_by_verified_email", "enabled", "created_at", "updated_at"
            FROM "auth"."upstream_provider"
            ORDER BY "id"
            "#,
        )
        .fetch_all(conn)
        .await
    }
}

/// Delete provider `id`; whether it existed. Fails with a foreign key
/// violation while an identity is linked through it.
#[derive(Debug, Clone, Copy)]
pub struct DeleteUpstreamProvider {
    pub id: UpstreamProviderId,
}

impl Query for DeleteUpstreamProvider {
    type Effect = Write<UpstreamProviderEntity>;
}

impl Execute<PgSource> for DeleteUpstreamProvider {
    type Output = bool;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let result = sqlx::query!(
            r#"DELETE FROM "auth"."upstream_provider" WHERE "id" = $1"#,
            self.id as UpstreamProviderId,
        )
        .execute(conn)
        .await?;
        Ok(result.rows_affected() > 0)
    }
}
