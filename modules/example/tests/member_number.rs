//! A member gets one number, however often it is issued.
//!
//! Needs PostgreSQL (`DATABASE_URL`; the test gets a fresh database).

use example::services::member_number::{IssueNumber, MemberNumberService};
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use sqlx::PgPool;
use uuid::Uuid;
use wakuwaku::entity::Db;
use wakuwaku::entity::sqlx::backend::PgSource;

async fn member(pool: &PgPool, username: &str) -> MemberId {
    let id = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO "membership"."subject" ("id", "kind") VALUES ($1, 'member')"#)
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."member" ("id", "state", "username", "display_name")
           VALUES ($1, 'active', $2, $2)"#,
    )
    .bind(id)
    .bind(username)
    .execute(pool)
    .await
    .unwrap();
    MemberId(id)
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_number_is_issued_once_per_member(pool: PgPool) {
    let first = member(&pool, "first").await;
    let second = member(&pool, "second").await;
    let numbers = MemberNumberService::new(Db::new(PgSource::new(pool.clone())));
    let issue = async |member| numbers.process(IssueNumber { member }).await.unwrap();

    let issued = issue(first).await.unwrap();
    let again = issue(first).await.unwrap();
    assert_eq!(issued.number, again.number);
    assert_eq!(issued.issued_at, again.issued_at);

    assert_ne!(issue(second).await.unwrap().number, issued.number);

    assert!(issue(MemberId(Uuid::now_v7())).await.is_none());
}
