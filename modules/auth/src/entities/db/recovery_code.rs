//! The `auth.recovery_code` table: each member's unused recovery codes, by
//! hash. A row is deleted when its code is used, when its member
//! regenerates the codes, and with the member when the member is purged.

use membership::entities::db::member::MemberId;
use sqlx::PgConnection;
use time::PrimitiveDateTime;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// A row of `auth.recovery_code`. `code_hash` has 32 bytes
/// (`utils::recovery_code::hash`) and is unique per member.
#[derive(Debug, Clone)]
pub struct RecoveryCodeEntity {
    pub member_id: MemberId,
    pub code_hash: Vec<u8>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
}

impl Entity for RecoveryCodeEntity {}

/// How many unused codes `member_id` has.
#[derive(Debug, Clone, Copy)]
pub struct CountRecoveryCodes {
    pub member_id: MemberId,
}

impl Query for CountRecoveryCodes {
    type Effect = Read<RecoveryCodeEntity>;
}

impl Execute<PgSource> for CountRecoveryCodes {
    type Output = i64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_scalar!(
            r#"SELECT count(*) AS "count!" FROM "auth"."recovery_code" WHERE "member_id" = $1"#,
            self.member_id as MemberId,
        )
        .fetch_one(conn)
        .await
    }
}

/// Use up the code of `member_id` hashed to `code_hash`; whether it had
/// one. Of two uses of one code, only one finds it.
#[derive(Debug)]
pub struct UseRecoveryCode {
    pub member_id: MemberId,
    pub code_hash: Vec<u8>,
}

impl Query for UseRecoveryCode {
    type Effect = Write<RecoveryCodeEntity>;
}

impl Execute<PgSource> for UseRecoveryCode {
    type Output = bool;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let result = sqlx::query!(
            r#"DELETE FROM "auth"."recovery_code" WHERE "member_id" = $1 AND "code_hash" = $2"#,
            self.member_id as MemberId,
            self.code_hash,
        )
        .execute(conn)
        .await?;
        Ok(result.rows_affected() > 0)
    }
}

/// Delete every code of `member_id`.
#[derive(Debug, Clone, Copy)]
pub struct DeleteRecoveryCodesOfMember {
    pub member_id: MemberId,
}

impl Query for DeleteRecoveryCodesOfMember {
    type Effect = Write<RecoveryCodeEntity>;
}

impl Execute<PgSource> for DeleteRecoveryCodesOfMember {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query!(
            r#"DELETE FROM "auth"."recovery_code" WHERE "member_id" = $1"#,
            self.member_id as MemberId,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

/// Add codes of `member_id`, one per hash in `code_hashes`, generated at
/// `at`. Fails with a unique violation for a hash the member has already,
/// with a foreign key violation if the member does not exist.
#[derive(Debug)]
pub struct InsertRecoveryCodes {
    pub member_id: MemberId,
    pub code_hashes: Vec<Vec<u8>>,
    pub at: PrimitiveDateTime,
}

impl Query for InsertRecoveryCodes {
    type Effect = Write<RecoveryCodeEntity>;
}

impl Execute<PgSource> for InsertRecoveryCodes {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file!(
            "sql/insert_recovery_codes.sql",
            self.member_id as MemberId,
            &self.code_hashes,
            self.at,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}
