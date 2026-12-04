//! The `auth.totp` table: each member's TOTP authenticator, at most one. A
//! row is replaced when its member enrols again, and deleted by its member
//! or with the member when the member is purged.

use membership::entities::db::member::MemberId;
use sqlx::PgConnection;
use time::PrimitiveDateTime;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// A row of `auth.totp`. `secret` has 16–64 bytes; `last_used_step` is not
/// negative.
#[derive(Debug, Clone)]
pub struct TotpEntity {
    pub member_id: MemberId,
    /// The shared secret, in plaintext.
    pub secret: Vec<u8>,
    /// The last time step a code was accepted for: Unix seconds / 30.
    pub last_used_step: i64,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC. `None`: never used to sign in.
    pub last_used_at: Option<PrimitiveDateTime>,
}

impl Entity for TotpEntity {}

/// The authenticator of `member_id`, if it has one.
#[derive(Debug, Clone, Copy)]
pub struct FindTotp {
    pub member_id: MemberId,
}

impl Query for FindTotp {
    type Effect = Read<TotpEntity>;
}

impl Execute<PgSource> for FindTotp {
    type Output = Option<TotpEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            TotpEntity,
            r#"
            SELECT
                "member_id" AS "member_id: MemberId", "secret", "last_used_step",
                "created_at", "last_used_at"
            FROM "auth"."totp"
            WHERE "member_id" = $1
            "#,
            self.member_id as MemberId,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Give `member_id` the authenticator `secret`, enrolled at `at` with a
/// code of `step`, replacing the one it had. Fails with a foreign key
/// violation if the member does not exist.
#[derive(Debug)]
pub struct SetTotp {
    pub member_id: MemberId,
    pub secret: Vec<u8>,
    pub step: i64,
    pub at: PrimitiveDateTime,
}

impl Query for SetTotp {
    type Effect = Write<TotpEntity>;
}

impl Execute<PgSource> for SetTotp {
    type Output = TotpEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            TotpEntity,
            "sql/set_totp.sql",
            self.member_id as MemberId,
            self.secret,
            self.step,
            self.at,
        )
        .fetch_one(conn)
        .await
    }
}

/// Record a sign-in at `at` with a code of `step` from the authenticator
/// `secret` of `member_id`. `false`, recording nothing, unless `step` is
/// past the last step used and the member still has that authenticator: of
/// two uses of one code, only one is recorded.
#[derive(Debug)]
pub struct RecordTotpUse {
    pub member_id: MemberId,
    pub secret: Vec<u8>,
    pub step: i64,
    pub at: PrimitiveDateTime,
}

impl Query for RecordTotpUse {
    type Effect = Write<TotpEntity>;
}

impl Execute<PgSource> for RecordTotpUse {
    type Output = bool;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let result = sqlx::query!(
            r#"
            UPDATE "auth"."totp" SET "last_used_step" = $3, "last_used_at" = $4
            WHERE "member_id" = $1 AND "secret" = $2 AND "last_used_step" < $3
            "#,
            self.member_id as MemberId,
            self.secret,
            self.step,
            self.at,
        )
        .execute(conn)
        .await?;
        Ok(result.rows_affected() > 0)
    }
}

/// Delete the authenticator of `member_id`; whether it had one.
#[derive(Debug, Clone, Copy)]
pub struct DeleteTotp {
    pub member_id: MemberId,
}

impl Query for DeleteTotp {
    type Effect = Write<TotpEntity>;
}

impl Execute<PgSource> for DeleteTotp {
    type Output = bool;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let result = sqlx::query!(
            r#"DELETE FROM "auth"."totp" WHERE "member_id" = $1"#,
            self.member_id as MemberId,
        )
        .execute(conn)
        .await?;
        Ok(result.rows_affected() > 0)
    }
}
