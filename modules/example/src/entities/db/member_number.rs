//! The `example.member_number` table: the number each member is given when
//! its account becomes active.

use membership::entities::db::member::MemberId;
use sqlx::PgConnection;
use time::PrimitiveDateTime;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// A row of `example.member_number`. `number` is unique.
#[derive(Debug, Clone)]
pub struct MemberNumberEntity {
    pub member_id: MemberId,
    /// Increasing, not gapless.
    pub number: i64,
    /// UTC.
    pub issued_at: PrimitiveDateTime,
}

impl Entity for MemberNumberEntity {}

/// Give `member_id` a number unless it has one. Outputs its row, or `None`
/// when the member no longer exists.
#[derive(Debug, Clone, Copy)]
pub struct IssueMemberNumber {
    pub member_id: MemberId,
}

impl Query for IssueMemberNumber {
    type Effect = Write<MemberNumberEntity>;
}

impl Execute<PgSource> for IssueMemberNumber {
    type Output = Option<MemberNumberEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let issued = sqlx::query_as!(
            MemberNumberEntity,
            r#"
            INSERT INTO "example"."member_number" ("member_id") VALUES ($1)
            ON CONFLICT ("member_id") DO UPDATE SET "member_id" = EXCLUDED."member_id"
            RETURNING "member_id" AS "member_id: MemberId", "number", "issued_at"
            "#,
            self.member_id as MemberId,
        )
        .fetch_one(conn)
        .await;
        match issued {
            Ok(row) => Ok(Some(row)),
            // The member was purged before its event was handled.
            Err(sqlx::Error::Database(error)) if error.is_foreign_key_violation() => Ok(None),
            Err(error) => Err(error),
        }
    }
}

/// The number of `member_id`, if it has one.
#[derive(Debug, Clone, Copy)]
pub struct FindMemberNumber {
    pub member_id: MemberId,
}

impl Query for FindMemberNumber {
    type Effect = Read<MemberNumberEntity>;
}

impl Execute<PgSource> for FindMemberNumber {
    type Output = Option<MemberNumberEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            MemberNumberEntity,
            r#"
            SELECT "member_id" AS "member_id: MemberId", "number", "issued_at"
            FROM "example"."member_number" WHERE "member_id" = $1
            "#,
            self.member_id as MemberId,
        )
        .fetch_optional(conn)
        .await
    }
}
