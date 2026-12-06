//! The `auth.session` table: signed-in browsers. A row is deleted when its
//! session is revoked or expires, and with its member when the member is
//! purged.

use crate::utils::method;
use crate::utils::token::TokenHash;
use membership::entities::db::member::MemberId;
use rebac::AuthMethod;
use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::postgres::{PgArgumentBuffer, PgTypeInfo, PgValueRef};
use sqlx::{Decode, Encode, PgConnection, Postgres, Type};
use std::net::IpAddr;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// The factors a session was signed in with, as `auth_methods` stores them
/// (`text[]` of [`method::name`]s).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthMethods(pub Vec<AuthMethod>);

impl Type<Postgres> for AuthMethods {
    fn type_info() -> PgTypeInfo {
        <Vec<String> as Type<Postgres>>::type_info()
    }

    fn compatible(ty: &PgTypeInfo) -> bool {
        <Vec<String> as Type<Postgres>>::compatible(ty)
    }
}

impl Encode<'_, Postgres> for AuthMethods {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        let names: Vec<&str> = self.0.iter().map(|&m| method::name(m)).collect();
        <Vec<&str> as Encode<Postgres>>::encode_by_ref(&names, buf)
    }
}

impl<'r> Decode<'r, Postgres> for AuthMethods {
    fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
        <Vec<String> as Decode<Postgres>>::decode(value)?
            .iter()
            .map(|name| {
                method::from_name(name)
                    .ok_or_else(|| format!("unknown auth method {name:?}").into())
            })
            .collect::<Result<_, BoxDynError>>()
            .map(Self)
    }
}

/// A row of `auth.session`. `auth_methods` is never empty and never holds
/// [`AuthMethod::ServiceSecret`]; `user_agent` has at most 512 characters.
#[derive(Debug, Clone)]
pub struct SessionEntity {
    pub id: Uuid,
    pub token_hash: TokenHash,
    pub member_id: MemberId,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC. At most a minute behind the last request.
    pub last_seen_at: PrimitiveDateTime,
    /// UTC. The absolute end, fixed at creation.
    pub expires_at: PrimitiveDateTime,
    /// UTC. When the member last proved who they are.
    pub authenticated_at: PrimitiveDateTime,
    pub auth_methods: AuthMethods,
    /// `None` if the web server did not forward it.
    pub ip: Option<IpAddr>,
    pub user_agent: Option<String>,
}

impl Entity for SessionEntity {}

/// A session a delete removed: what its announcement and the cache need.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeletedSession {
    pub id: Uuid,
    pub member_id: MemberId,
    pub token_hash: TokenHash,
}

/// Add a session signed in at `at`. Fails with a unique violation on a
/// token hash collision, with a foreign key violation if the member does
/// not exist.
#[derive(Debug)]
pub struct InsertSession {
    pub id: Uuid,
    pub token_hash: TokenHash,
    pub member_id: MemberId,
    pub at: PrimitiveDateTime,
    pub expires_at: PrimitiveDateTime,
    pub auth_methods: AuthMethods,
    pub ip: Option<IpAddr>,
    pub user_agent: Option<String>,
}

impl Query for InsertSession {
    type Effect = Write<SessionEntity>;
}

impl Execute<PgSource> for InsertSession {
    type Output = SessionEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            SessionEntity,
            r#"
            INSERT INTO "auth"."session" (
                "id", "token_hash", "member_id", "created_at", "last_seen_at", "expires_at",
                "authenticated_at", "auth_methods", "ip", "user_agent"
            )
            VALUES ($1, $2, $3, $4, $4, $5, $4, $6, $7, $8)
            RETURNING
                "id", "token_hash" AS "token_hash: TokenHash", "member_id" AS "member_id: MemberId",
                "created_at", "last_seen_at", "expires_at", "authenticated_at",
                "auth_methods" AS "auth_methods: AuthMethods", "ip" AS "ip: IpAddr", "user_agent"
            "#,
            self.id,
            self.token_hash as TokenHash,
            self.member_id as MemberId,
            self.at,
            self.expires_at,
            self.auth_methods as AuthMethods,
            self.ip as Option<IpAddr>,
            self.user_agent,
        )
        .fetch_one(conn)
        .await
    }
}

/// The session whose token hashes to `token_hash`.
#[derive(Debug, Clone, Copy)]
pub struct FindSessionByTokenHash {
    pub token_hash: TokenHash,
}

impl Query for FindSessionByTokenHash {
    type Effect = Read<SessionEntity>;
}

impl Execute<PgSource> for FindSessionByTokenHash {
    type Output = Option<SessionEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            SessionEntity,
            r#"
            SELECT
                "id", "token_hash" AS "token_hash: TokenHash", "member_id" AS "member_id: MemberId",
                "created_at", "last_seen_at", "expires_at", "authenticated_at",
                "auth_methods" AS "auth_methods: AuthMethods", "ip" AS "ip: IpAddr", "user_agent"
            FROM "auth"."session"
            WHERE "token_hash" = $1
            "#,
            self.token_hash as TokenHash,
        )
        .fetch_optional(conn)
        .await
    }
}

/// The session `id`.
#[derive(Debug, Clone, Copy)]
pub struct FindSession {
    pub id: Uuid,
}

impl Query for FindSession {
    type Effect = Read<SessionEntity>;
}

impl Execute<PgSource> for FindSession {
    type Output = Option<SessionEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            SessionEntity,
            r#"
            SELECT
                "id", "token_hash" AS "token_hash: TokenHash", "member_id" AS "member_id: MemberId",
                "created_at", "last_seen_at", "expires_at", "authenticated_at",
                "auth_methods" AS "auth_methods: AuthMethods", "ip" AS "ip: IpAddr", "user_agent"
            FROM "auth"."session"
            WHERE "id" = $1
            "#,
            self.id,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Record a request on session `id` at `at`.
#[derive(Debug, Clone, Copy)]
pub struct TouchSession {
    pub id: Uuid,
    pub at: PrimitiveDateTime,
}

impl Query for TouchSession {
    type Effect = Write<SessionEntity>;
}

impl Execute<PgSource> for TouchSession {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query!(
            r#"UPDATE "auth"."session" SET "last_seen_at" = $2 WHERE "id" = $1"#,
            self.id,
            self.at,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

/// Record that the member of session `id` proved who they are again at
/// `at`, with `auth_methods`. The session's token hash, or `None` if the
/// member has no such session.
#[derive(Debug)]
pub struct Reauthenticate {
    pub id: Uuid,
    pub member_id: MemberId,
    pub at: PrimitiveDateTime,
    pub auth_methods: AuthMethods,
}

impl Query for Reauthenticate {
    type Effect = Write<SessionEntity>;
}

impl Execute<PgSource> for Reauthenticate {
    type Output = Option<TokenHash>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let row = sqlx::query!(
            r#"
            UPDATE "auth"."session" SET "authenticated_at" = $3, "auth_methods" = $4
            WHERE "id" = $1 AND "member_id" = $2
            RETURNING "token_hash" AS "token_hash: TokenHash"
            "#,
            self.id,
            self.member_id as MemberId,
            self.at,
            self.auth_methods as AuthMethods,
        )
        .fetch_optional(conn)
        .await?;
        Ok(row.map(|row| row.token_hash))
    }
}

/// The sessions of a member, newest first, ended ones included.
#[derive(Debug, Clone, Copy)]
pub struct ListSessionsOfMember {
    pub member_id: MemberId,
}

impl Query for ListSessionsOfMember {
    type Effect = Read<SessionEntity>;
}

impl Execute<PgSource> for ListSessionsOfMember {
    type Output = Vec<SessionEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            SessionEntity,
            r#"
            SELECT
                "id", "token_hash" AS "token_hash: TokenHash", "member_id" AS "member_id: MemberId",
                "created_at", "last_seen_at", "expires_at", "authenticated_at",
                "auth_methods" AS "auth_methods: AuthMethods", "ip" AS "ip: IpAddr", "user_agent"
            FROM "auth"."session"
            WHERE "member_id" = $1
            ORDER BY "id" DESC
            "#,
            self.member_id as MemberId,
        )
        .fetch_all(conn)
        .await
    }
}

/// Delete session `id` of `member_id`; its token hash, or `None` if the
/// member has no such session.
#[derive(Debug, Clone, Copy)]
pub struct DeleteSession {
    pub id: Uuid,
    pub member_id: MemberId,
}

impl Query for DeleteSession {
    type Effect = Write<SessionEntity>;
}

impl Execute<PgSource> for DeleteSession {
    type Output = Option<TokenHash>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let row = sqlx::query!(
            r#"
            DELETE FROM "auth"."session" WHERE "id" = $1 AND "member_id" = $2
            RETURNING "token_hash" AS "token_hash: TokenHash"
            "#,
            self.id,
            self.member_id as MemberId,
        )
        .fetch_optional(conn)
        .await?;
        Ok(row.map(|row| row.token_hash))
    }
}

/// Delete every session of a member.
#[derive(Debug, Clone, Copy)]
pub struct DeleteSessionsOfMember {
    pub member_id: MemberId,
}

impl Query for DeleteSessionsOfMember {
    type Effect = Write<SessionEntity>;
}

impl Execute<PgSource> for DeleteSessionsOfMember {
    type Output = Vec<DeletedSession>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            DeletedSession,
            r#"
            DELETE FROM "auth"."session" WHERE "member_id" = $1
            RETURNING
                "id", "member_id" AS "member_id: MemberId", "token_hash" AS "token_hash: TokenHash"
            "#,
            self.member_id as MemberId,
        )
        .fetch_all(conn)
        .await
    }
}

/// Delete every session of a member except `keep`.
#[derive(Debug, Clone, Copy)]
pub struct DeleteOtherSessionsOfMember {
    pub member_id: MemberId,
    pub keep: Uuid,
}

impl Query for DeleteOtherSessionsOfMember {
    type Effect = Write<SessionEntity>;
}

impl Execute<PgSource> for DeleteOtherSessionsOfMember {
    type Output = Vec<DeletedSession>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            DeletedSession,
            r#"
            DELETE FROM "auth"."session" WHERE "member_id" = $1 AND "id" <> $2
            RETURNING
                "id", "member_id" AS "member_id: MemberId", "token_hash" AS "token_hash: TokenHash"
            "#,
            self.member_id as MemberId,
            self.keep,
        )
        .fetch_all(conn)
        .await
    }
}

/// Delete every session that ended: past its absolute end at `now`, or not
/// seen since `idle_before`.
#[derive(Debug, Clone, Copy)]
pub struct DeleteExpiredSessions {
    pub now: PrimitiveDateTime,
    pub idle_before: PrimitiveDateTime,
}

impl Query for DeleteExpiredSessions {
    type Effect = Write<SessionEntity>;
}

impl Execute<PgSource> for DeleteExpiredSessions {
    type Output = Vec<DeletedSession>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            DeletedSession,
            r#"
            DELETE FROM "auth"."session" WHERE "expires_at" <= $1 OR "last_seen_at" <= $2
            RETURNING
                "id", "member_id" AS "member_id: MemberId", "token_hash" AS "token_hash: TokenHash"
            "#,
            self.now,
            self.idle_before,
        )
        .fetch_all(conn)
        .await
    }
}
