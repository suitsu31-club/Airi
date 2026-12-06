//! The `connection.token_grant`, `access_token` and `refresh_token` tables:
//! what the token endpoint issued. A grant is one redeemed authorization
//! code (bound to the member's session, and deleted with it) or one
//! `client_credentials` request of a service account; its tokens are
//! deleted with it.

use crate::entities::db::application::ApplicationId;
use crate::utils::token::TokenHash;
use membership::entities::db::member::MemberId;
use membership::entities::db::service_account::ServiceAccountId;
use sqlx::PgConnection;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// The ID of a token grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct TokenGrantId(pub Uuid);

/// A row of `connection.token_grant`.
///
/// Exactly one holder is set: a member's grant has `member_id`,
/// `session_id`, `auth_time` and `auth_methods` and no
/// `service_account_id`; a service account's grant has `service_account_id`
/// and none of the others.
#[derive(Debug, Clone)]
pub struct TokenGrantEntity {
    /// The authorization code's grant ID, or generated for a service
    /// account.
    pub id: TokenGrantId,
    /// The tokens' audience; for a member's grant also the client that
    /// redeemed the code.
    pub application_id: ApplicationId,
    pub member_id: Option<MemberId>,
    /// The member's session the grant is bound to.
    pub session_id: Option<Uuid>,
    pub service_account_id: Option<ServiceAccountId>,
    /// Sorted and deduplicated; empty for a service account.
    pub scopes: Vec<String>,
    /// UTC. When the member authenticated.
    pub auth_time: Option<PrimitiveDateTime>,
    /// The [`method::name`](auth::utils::method::name)s the member
    /// authenticated with.
    pub auth_methods: Option<Vec<String>>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC. When its last token expires.
    pub expires_at: PrimitiveDateTime,
}

impl Entity for TokenGrantEntity {}

/// A row of `connection.access_token`.
#[derive(Debug, Clone)]
pub struct AccessTokenEntity {
    pub token_hash: TokenHash,
    pub grant_id: TokenGrantId,
    /// Sorted; the grant's scopes, or fewer when a refresh narrowed them.
    pub scopes: Vec<String>,
    /// UTC.
    pub issued_at: PrimitiveDateTime,
    /// UTC.
    pub expires_at: PrimitiveDateTime,
}

impl Entity for AccessTokenEntity {}

/// A row of `connection.refresh_token`. A grant has at most one token
/// whose `used_at` is `None`.
#[derive(Debug, Clone)]
pub struct RefreshTokenEntity {
    pub token_hash: TokenHash,
    pub grant_id: TokenGrantId,
    /// UTC.
    pub issued_at: PrimitiveDateTime,
    /// UTC.
    pub expires_at: PrimitiveDateTime,
    /// UTC. When it was exchanged for its successor; `None` for the
    /// grant's current token.
    pub used_at: Option<PrimitiveDateTime>,
}

impl Entity for RefreshTokenEntity {}

/// Add a grant. Fails with a foreign key violation if its application,
/// member, session or service account doesn't exist
/// (`token_grant_session` for the session).
#[derive(Debug)]
pub struct InsertTokenGrant {
    pub grant: TokenGrantEntity,
}

impl Query for InsertTokenGrant {
    type Effect = Write<TokenGrantEntity>;
}

impl Execute<PgSource> for InsertTokenGrant {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let grant = self.grant;
        sqlx::query!(
            r#"
            INSERT INTO "connection"."token_grant"
                ("id", "application_id", "member_id", "session_id", "service_account_id",
                 "scopes", "auth_time", "auth_methods", "created_at", "expires_at")
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
            "#,
            grant.id as TokenGrantId,
            grant.application_id as ApplicationId,
            grant.member_id as Option<MemberId>,
            grant.session_id,
            grant.service_account_id as Option<ServiceAccountId>,
            &grant.scopes,
            grant.auth_time,
            grant.auth_methods.as_deref(),
            grant.created_at,
            grant.expires_at,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

/// The grant `id`.
#[derive(Debug, Clone, Copy)]
pub struct FindTokenGrant {
    pub id: TokenGrantId,
}

impl Query for FindTokenGrant {
    type Effect = Read<TokenGrantEntity>;
}

impl Execute<PgSource> for FindTokenGrant {
    type Output = Option<TokenGrantEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            TokenGrantEntity,
            r#"
            SELECT
                "id" AS "id: TokenGrantId", "application_id" AS "application_id: ApplicationId",
                "member_id" AS "member_id: MemberId", "session_id",
                "service_account_id" AS "service_account_id: ServiceAccountId",
                "scopes", "auth_time", "auth_methods", "created_at", "expires_at"
            FROM "connection"."token_grant"
            WHERE "id" = $1
            "#,
            self.id as TokenGrantId,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Make grant `id` expire at `expires_at`, unless it already expires later.
#[derive(Debug, Clone, Copy)]
pub struct ExtendTokenGrant {
    pub id: TokenGrantId,
    pub expires_at: PrimitiveDateTime,
}

impl Query for ExtendTokenGrant {
    type Effect = Write<TokenGrantEntity>;
}

impl Execute<PgSource> for ExtendTokenGrant {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query!(
            r#"
            UPDATE "connection"."token_grant" SET "expires_at" = GREATEST("expires_at", $2)
            WHERE "id" = $1
            "#,
            self.id as TokenGrantId,
            self.expires_at,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

/// Delete grant `id` and its tokens; whether it existed.
#[derive(Debug, Clone, Copy)]
pub struct DeleteTokenGrant {
    pub id: TokenGrantId,
}

impl Query for DeleteTokenGrant {
    type Effect = Write<TokenGrantEntity>;
}

impl Execute<PgSource> for DeleteTokenGrant {
    type Output = bool;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let result = sqlx::query!(
            r#"DELETE FROM "connection"."token_grant" WHERE "id" = $1"#,
            self.id as TokenGrantId,
        )
        .execute(conn)
        .await?;
        Ok(result.rows_affected() > 0)
    }
}

/// Delete every grant of `member_id` for `application_id`; how many.
#[derive(Debug, Clone, Copy)]
pub struct DeleteTokenGrantsOf {
    pub member_id: MemberId,
    pub application_id: ApplicationId,
}

impl Query for DeleteTokenGrantsOf {
    type Effect = Write<TokenGrantEntity>;
}

impl Execute<PgSource> for DeleteTokenGrantsOf {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let result = sqlx::query!(
            r#"
            DELETE FROM "connection"."token_grant"
            WHERE "member_id" = $1 AND "application_id" = $2
            "#,
            self.member_id as MemberId,
            self.application_id as ApplicationId,
        )
        .execute(conn)
        .await?;
        Ok(result.rows_affected())
    }
}

/// Delete every grant whose last token expired by `now`; how many.
#[derive(Debug, Clone, Copy)]
pub struct DeleteExpiredTokenGrants {
    pub now: PrimitiveDateTime,
}

impl Query for DeleteExpiredTokenGrants {
    type Effect = Write<TokenGrantEntity>;
}

impl Execute<PgSource> for DeleteExpiredTokenGrants {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let result = sqlx::query!(
            r#"DELETE FROM "connection"."token_grant" WHERE "expires_at" <= $1"#,
            self.now,
        )
        .execute(conn)
        .await?;
        Ok(result.rows_affected())
    }
}

/// Add an access token. Fails with a unique violation on a hash collision.
#[derive(Debug)]
pub struct InsertAccessToken {
    pub token: AccessTokenEntity,
}

impl Query for InsertAccessToken {
    type Effect = Write<AccessTokenEntity>;
}

impl Execute<PgSource> for InsertAccessToken {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let token = self.token;
        sqlx::query!(
            r#"
            INSERT INTO "connection"."access_token"
                ("token_hash", "grant_id", "scopes", "issued_at", "expires_at")
            VALUES ($1, $2, $3, $4, $5)
            "#,
            token.token_hash as TokenHash,
            token.grant_id as TokenGrantId,
            &token.scopes,
            token.issued_at,
            token.expires_at,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

/// The access token that hashes to `token_hash`, expired or not.
#[derive(Debug, Clone, Copy)]
pub struct FindAccessToken {
    pub token_hash: TokenHash,
}

impl Query for FindAccessToken {
    type Effect = Read<AccessTokenEntity>;
}

impl Execute<PgSource> for FindAccessToken {
    type Output = Option<AccessTokenEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            AccessTokenEntity,
            r#"
            SELECT
                "token_hash" AS "token_hash: TokenHash", "grant_id" AS "grant_id: TokenGrantId",
                "scopes", "issued_at", "expires_at"
            FROM "connection"."access_token"
            WHERE "token_hash" = $1
            "#,
            self.token_hash as TokenHash,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Delete the access token that hashes to `token_hash`; whether it existed.
#[derive(Debug, Clone, Copy)]
pub struct DeleteAccessToken {
    pub token_hash: TokenHash,
}

impl Query for DeleteAccessToken {
    type Effect = Write<AccessTokenEntity>;
}

impl Execute<PgSource> for DeleteAccessToken {
    type Output = bool;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let result = sqlx::query!(
            r#"DELETE FROM "connection"."access_token" WHERE "token_hash" = $1"#,
            self.token_hash as TokenHash,
        )
        .execute(conn)
        .await?;
        Ok(result.rows_affected() > 0)
    }
}

/// Add a refresh token. Fails with a unique violation on a hash collision,
/// or (`refresh_token_current`) if its grant has a current one already.
#[derive(Debug)]
pub struct InsertRefreshToken {
    pub token: RefreshTokenEntity,
}

impl Query for InsertRefreshToken {
    type Effect = Write<RefreshTokenEntity>;
}

impl Execute<PgSource> for InsertRefreshToken {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let token = self.token;
        sqlx::query!(
            r#"
            INSERT INTO "connection"."refresh_token"
                ("token_hash", "grant_id", "issued_at", "expires_at", "used_at")
            VALUES ($1, $2, $3, $4, $5)
            "#,
            token.token_hash as TokenHash,
            token.grant_id as TokenGrantId,
            token.issued_at,
            token.expires_at,
            token.used_at,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

/// The refresh token that hashes to `token_hash`, expired or used or not.
#[derive(Debug, Clone, Copy)]
pub struct FindRefreshToken {
    pub token_hash: TokenHash,
}

impl Query for FindRefreshToken {
    type Effect = Read<RefreshTokenEntity>;
}

impl Execute<PgSource> for FindRefreshToken {
    type Output = Option<RefreshTokenEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            RefreshTokenEntity,
            r#"
            SELECT
                "token_hash" AS "token_hash: TokenHash", "grant_id" AS "grant_id: TokenGrantId",
                "issued_at", "expires_at", "used_at"
            FROM "connection"."refresh_token"
            WHERE "token_hash" = $1
            "#,
            self.token_hash as TokenHash,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Lock the refresh token that hashes to `token_hash` for the rest of the
/// transaction; `None` if there is none.
#[derive(Debug, Clone, Copy)]
pub struct LockRefreshToken {
    pub token_hash: TokenHash,
}

impl Query for LockRefreshToken {
    type Effect = Write<RefreshTokenEntity>;
}

impl Execute<PgSource> for LockRefreshToken {
    type Output = Option<RefreshTokenEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            RefreshTokenEntity,
            r#"
            SELECT
                "token_hash" AS "token_hash: TokenHash", "grant_id" AS "grant_id: TokenGrantId",
                "issued_at", "expires_at", "used_at"
            FROM "connection"."refresh_token"
            WHERE "token_hash" = $1
            FOR UPDATE
            "#,
            self.token_hash as TokenHash,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Record that the refresh token that hashes to `token_hash` was exchanged
/// for its successor at `at`.
#[derive(Debug, Clone, Copy)]
pub struct MarkRefreshTokenUsed {
    pub token_hash: TokenHash,
    pub at: PrimitiveDateTime,
}

impl Query for MarkRefreshTokenUsed {
    type Effect = Write<RefreshTokenEntity>;
}

impl Execute<PgSource> for MarkRefreshTokenUsed {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query!(
            r#"UPDATE "connection"."refresh_token" SET "used_at" = $2 WHERE "token_hash" = $1"#,
            self.token_hash as TokenHash,
            self.at,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}
