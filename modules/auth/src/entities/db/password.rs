//! The `auth.password` table: each member's password hash, at most one. A
//! row is replaced when its member sets a new password, and deleted with
//! the member when the member is purged, or when the enrolment it was set
//! in could not activate its member.

use membership::entities::db::member::MemberId;
use sqlx::PgConnection;
use time::PrimitiveDateTime;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// A row of `auth.password`. `hash` is a PHC string.
#[derive(Debug, Clone)]
pub struct PasswordEntity {
    pub member_id: MemberId,
    pub hash: String,
    /// UTC. When the member last set it.
    pub changed_at: PrimitiveDateTime,
}

impl Entity for PasswordEntity {}

/// The password of `member_id`, if it has one.
#[derive(Debug, Clone, Copy)]
pub struct FindPassword {
    pub member_id: MemberId,
}

impl Query for FindPassword {
    type Effect = Read<PasswordEntity>;
}

impl Execute<PgSource> for FindPassword {
    type Output = Option<PasswordEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            PasswordEntity,
            r#"
            SELECT "member_id" AS "member_id: MemberId", "hash", "changed_at"
            FROM "auth"."password"
            WHERE "member_id" = $1
            "#,
            self.member_id as MemberId,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Set the password of `member_id` to `hash`, changed at `at`, replacing
/// the one it had. Fails with a foreign key violation if the member does
/// not exist.
#[derive(Debug)]
pub struct SetPassword {
    pub member_id: MemberId,
    pub hash: String,
    pub at: PrimitiveDateTime,
}

impl Query for SetPassword {
    type Effect = Write<PasswordEntity>;
}

impl Execute<PgSource> for SetPassword {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file!(
            "sql/set_password.sql",
            self.member_id as MemberId,
            self.hash,
            self.at,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

/// Delete the password of `member_id`, if it has one.
#[derive(Debug, Clone, Copy)]
pub struct DeletePassword {
    pub member_id: MemberId,
}

impl Query for DeletePassword {
    type Effect = Write<PasswordEntity>;
}

impl Execute<PgSource> for DeletePassword {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query!(
            r#"DELETE FROM "auth"."password" WHERE "member_id" = $1"#,
            self.member_id as MemberId,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

/// Rewrite the hash of `member_id`'s password from `old` to `new`, which
/// hashes the same password with other parameters. `false`, rewriting
/// nothing, when the hash is no longer `old`: the member set another
/// password meanwhile.
#[derive(Debug)]
pub struct RehashPassword {
    pub member_id: MemberId,
    pub old: String,
    pub new: String,
}

impl Query for RehashPassword {
    type Effect = Write<PasswordEntity>;
}

impl Execute<PgSource> for RehashPassword {
    type Output = bool;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let result = sqlx::query!(
            r#"UPDATE "auth"."password" SET "hash" = $3 WHERE "member_id" = $1 AND "hash" = $2"#,
            self.member_id as MemberId,
            self.old,
            self.new,
        )
        .execute(conn)
        .await?;
        Ok(result.rows_affected() > 0)
    }
}
