//! The `membership.service_account` table: machines that act through the
//! API, under `/b/{username}`. A service account is a
//! [subject](crate::entities::db::subject), not a member: it joins groups
//! and holds grants like a member, but never holds root or secret.

use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::postgres::{PgArgumentBuffer, PgTypeInfo, PgValueRef};
use sqlx::{Decode, Encode, PgConnection, Postgres, Type};
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

use crate::entities::db::member::escape_like;

/// The service account's ID; also its
/// [`SubjectId`](crate::entities::db::subject::SubjectId).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct ServiceAccountId(pub Uuid);

impl ServiceAccountId {
    /// A fresh, time-ordered ID.
    pub fn generate() -> Self {
        Self(Uuid::now_v7())
    }
}

/// Where a service account is in its lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceAccountState {
    Active,
    /// Denied every check; can be reinstated.
    Suspended,
    /// Restorable tombstone, purged after the configured delay.
    Deleted,
}

impl ServiceAccountState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Suspended => "suspended",
            Self::Deleted => "deleted",
        }
    }
}

impl Type<Postgres> for ServiceAccountState {
    fn type_info() -> PgTypeInfo {
        <&str as Type<Postgres>>::type_info()
    }

    fn compatible(ty: &PgTypeInfo) -> bool {
        <&str as Type<Postgres>>::compatible(ty)
    }
}

impl Encode<'_, Postgres> for ServiceAccountState {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        <&str as Encode<Postgres>>::encode(self.as_str(), buf)
    }
}

impl<'r> Decode<'r, Postgres> for ServiceAccountState {
    fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
        match <&str as Decode<Postgres>>::decode(value)? {
            "active" => Ok(Self::Active),
            "suspended" => Ok(Self::Suspended),
            "deleted" => Ok(Self::Deleted),
            other => Err(format!("unknown service account state {other:?}").into()),
        }
    }
}

/// A row of `membership.service_account`. `deleted_at` is set exactly when
/// it is [`Deleted`](ServiceAccountState::Deleted).
#[derive(Debug, Clone)]
pub struct ServiceAccountEntity {
    pub id: ServiceAccountId,
    pub state: ServiceAccountState,
    /// Unique among service accounts (members have their own namespace);
    /// the `/b/{username}` path segment, with the member username rule.
    pub username: String,
    /// Free text, not unique, NFC.
    pub display_name: String,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC.
    pub updated_at: PrimitiveDateTime,
    /// UTC; set exactly when the service account is deleted.
    pub deleted_at: Option<PrimitiveDateTime>,
}

impl Entity for ServiceAccountEntity {}

/// A page of service accounts, newest first, filtered like
/// [`ListMembers`](crate::entities::db::member::ListMembers).
#[derive(Debug)]
pub struct ListServiceAccounts {
    pub before: Option<ServiceAccountId>,
    pub state: Option<ServiceAccountState>,
    pub query: Option<String>,
    pub limit: i64,
}

impl Query for ListServiceAccounts {
    type Effect = Read<ServiceAccountEntity>;
}

impl Execute<PgSource> for ListServiceAccounts {
    type Output = Vec<ServiceAccountEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            ServiceAccountEntity,
            "sql/list_service_accounts.sql",
            self.before as Option<ServiceAccountId>,
            self.state as Option<ServiceAccountState>,
            self.query.as_deref().map(escape_like),
            self.limit,
        )
        .fetch_all(conn)
        .await
    }
}

/// Add an `active` service account. Its
/// [subject](crate::entities::db::subject::InsertSubject) must exist. Fails
/// with a unique violation if `username` is taken.
#[derive(Debug)]
pub struct InsertServiceAccount {
    pub id: ServiceAccountId,
    pub username: String,
    pub display_name: String,
}

impl Query for InsertServiceAccount {
    type Effect = Write<ServiceAccountEntity>;
}

impl Execute<PgSource> for InsertServiceAccount {
    type Output = ServiceAccountEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            ServiceAccountEntity,
            r#"
            INSERT INTO "membership"."service_account" ("id", "state", "username", "display_name")
            VALUES ($1, 'active', $2, $3)
            RETURNING
                "id" AS "id: ServiceAccountId", "state" AS "state: ServiceAccountState",
                "username", "display_name", "created_at", "updated_at", "deleted_at"
            "#,
            self.id as ServiceAccountId,
            self.username,
            self.display_name,
        )
        .fetch_one(conn)
        .await
    }
}

/// One service account, `None` if it doesn't exist.
#[derive(Debug, Clone, Copy)]
pub struct FindServiceAccount {
    pub id: ServiceAccountId,
}

impl Query for FindServiceAccount {
    type Effect = Read<ServiceAccountEntity>;
}

impl Execute<PgSource> for FindServiceAccount {
    type Output = Option<ServiceAccountEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            ServiceAccountEntity,
            r#"
            SELECT
                "id" AS "id: ServiceAccountId", "state" AS "state: ServiceAccountState",
                "username", "display_name", "created_at", "updated_at", "deleted_at"
            FROM "membership"."service_account"
            WHERE "id" = $1
            "#,
            self.id as ServiceAccountId,
        )
        .fetch_optional(conn)
        .await
    }
}

/// One service account, locked until the transaction ends (`FOR UPDATE`);
/// `None` if it doesn't exist. Run it inside a transaction flow before
/// changing the state.
#[derive(Debug, Clone, Copy)]
pub struct LockServiceAccount {
    pub id: ServiceAccountId,
}

impl Query for LockServiceAccount {
    type Effect = Write<ServiceAccountEntity>;
}

impl Execute<PgSource> for LockServiceAccount {
    type Output = Option<ServiceAccountEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            ServiceAccountEntity,
            r#"
            SELECT
                "id" AS "id: ServiceAccountId", "state" AS "state: ServiceAccountState",
                "username", "display_name", "created_at", "updated_at", "deleted_at"
            FROM "membership"."service_account"
            WHERE "id" = $1
            FOR UPDATE
            "#,
            self.id as ServiceAccountId,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Move an existing service account to `state`, with `deleted_at` (set
/// exactly when `state` is [`Deleted`](ServiceAccountState::Deleted)), at
/// `at` (UTC).
#[derive(Debug, Clone, Copy)]
pub struct SetServiceAccountState {
    pub id: ServiceAccountId,
    pub state: ServiceAccountState,
    pub deleted_at: Option<PrimitiveDateTime>,
    pub at: PrimitiveDateTime,
}

impl Query for SetServiceAccountState {
    type Effect = Write<ServiceAccountEntity>;
}

impl Execute<PgSource> for SetServiceAccountState {
    type Output = ServiceAccountEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            ServiceAccountEntity,
            r#"
            UPDATE "membership"."service_account"
            SET "state" = $2, "deleted_at" = $3, "updated_at" = $4
            WHERE "id" = $1
            RETURNING
                "id" AS "id: ServiceAccountId", "state" AS "state: ServiceAccountState",
                "username", "display_name", "created_at", "updated_at", "deleted_at"
            "#,
            self.id as ServiceAccountId,
            self.state as ServiceAccountState,
            self.deleted_at,
            self.at,
        )
        .fetch_one(conn)
        .await
    }
}

/// Change the display name of a service account that isn't deleted, at `at`
/// (UTC). `None` if no such service account exists or it is deleted.
#[derive(Debug)]
pub struct SetServiceAccountDisplayName {
    pub id: ServiceAccountId,
    pub display_name: String,
    pub at: PrimitiveDateTime,
}

impl Query for SetServiceAccountDisplayName {
    type Effect = Write<ServiceAccountEntity>;
}

impl Execute<PgSource> for SetServiceAccountDisplayName {
    type Output = Option<ServiceAccountEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            ServiceAccountEntity,
            r#"
            UPDATE "membership"."service_account"
            SET "display_name" = $2, "updated_at" = $3
            WHERE "id" = $1 AND "state" <> 'deleted'
            RETURNING
                "id" AS "id: ServiceAccountId", "state" AS "state: ServiceAccountState",
                "username", "display_name", "created_at", "updated_at", "deleted_at"
            "#,
            self.id as ServiceAccountId,
            self.display_name,
            self.at,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Change the username of a service account that isn't deleted, at `at`
/// (UTC). `None` if no such service account exists or it is deleted; a
/// unique violation if `username` is taken.
#[derive(Debug)]
pub struct SetServiceAccountUsername {
    pub id: ServiceAccountId,
    pub username: String,
    pub at: PrimitiveDateTime,
}

impl Query for SetServiceAccountUsername {
    type Effect = Write<ServiceAccountEntity>;
}

impl Execute<PgSource> for SetServiceAccountUsername {
    type Output = Option<ServiceAccountEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            ServiceAccountEntity,
            r#"
            UPDATE "membership"."service_account"
            SET "username" = $2, "updated_at" = $3
            WHERE "id" = $1 AND "state" <> 'deleted'
            RETURNING
                "id" AS "id: ServiceAccountId", "state" AS "state: ServiceAccountState",
                "username", "display_name", "created_at", "updated_at", "deleted_at"
            "#,
            self.id as ServiceAccountId,
            self.username,
            self.at,
        )
        .fetch_optional(conn)
        .await
    }
}
