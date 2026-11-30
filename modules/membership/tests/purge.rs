//! The purge job deletes members and service accounts deleted longer ago
//! than `purge_after_days`, with every row keyed by them, and keeps recent
//! tombstones and live subjects.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`; `IGGY_STREAM`, default `airi`,
//! with the `membership_*` topics provisioned).

use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use kanau::processor::Processor;
use membership::config::MembershipConfig;
use membership::hooks::purge::PurgeDeletedSubjects;
use membership::services::authz_cache::membership_db;
use sqlx::PgPool;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use uuid::Uuid;
use wakuwaku::CronTick;
use wakuwaku::deps::iggy::prelude::{Client, IggyClient};
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::iggy::Publisher;

const IDENTITY_ADMIN: &str = "00000000-0000-7000-8000-000000000002";
const GROUP_MAINTAINER: &str = "00000000-0000-7000-8000-000000000003";
const DAY: Duration = Duration::from_secs(86_400);

async fn redis() -> RedisDb<ReadWrite> {
    let connection = redis::Client::open(
        std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379".into()),
    )
    .unwrap()
    .get_connection_manager()
    .await
    .unwrap();
    Db::new(RedisSource::new(connection))
}

async fn publisher() -> Publisher {
    let client = IggyClient::from_connection_string(
        &std::env::var("IGGY_URL").unwrap_or_else(|_| "iggy://iggy:iggy@127.0.0.1:8090".into()),
    )
    .unwrap();
    client.connect().await.unwrap();
    Publisher::new(
        Arc::new(client),
        &std::env::var("IGGY_STREAM").unwrap_or_else(|_| "airi".into()),
    )
    .unwrap()
}

/// A member or service account (`kind`), deleted `deleted_days_ago` days
/// ago or active, in `group` with a maintainer grant there, holding identity
/// admin; a member also has a contact address.
async fn subject(
    pool: &PgPool,
    kind: &str,
    username: &str,
    deleted_days_ago: Option<i32>,
    group: Uuid,
) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO "membership"."subject" ("id", "kind") VALUES ($1, $2)"#)
        .bind(id)
        .bind(kind)
        .execute(pool)
        .await
        .unwrap();
    let insert = if kind == "member" {
        r#"INSERT INTO "membership"."member" ("id", "state", "username", "display_name", "deleted_at")
           VALUES ($1, CASE WHEN $3::int IS NULL THEN 'active' ELSE 'deleted' END, $2, $2,
                   (now() AT TIME ZONE 'UTC') - make_interval(days => $3))"#
    } else {
        r#"INSERT INTO "membership"."service_account" ("id", "state", "username", "display_name", "deleted_at")
           VALUES ($1, CASE WHEN $3::int IS NULL THEN 'active' ELSE 'deleted' END, $2, $2,
                   (now() AT TIME ZONE 'UTC') - make_interval(days => $3))"#
    };
    sqlx::query(insert)
        .bind(id)
        .bind(username)
        .bind(deleted_days_ago)
        .execute(pool)
        .await
        .unwrap();
    if kind == "member" {
        sqlx::query(
            r#"INSERT INTO "membership"."contact_address" ("id", "member_id", "address", "is_primary")
               VALUES ($1, $2, $3, true)"#,
        )
        .bind(Uuid::now_v7())
        .bind(id)
        .bind(format!("{username}@example.com"))
        .execute(pool)
        .await
        .unwrap();
    }
    sqlx::query(
        r#"INSERT INTO "membership"."group_membership" ("group_id", "subject_id") VALUES ($1, $2)"#,
    )
    .bind(group)
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."group_role_grant" ("id", "role_id", "group_id", "subject_id")
           VALUES ($1, $2::uuid, $3, $4)"#,
    )
    .bind(Uuid::now_v7())
    .bind(GROUP_MAINTAINER)
    .bind(group)
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."organization_role_grant"
               ("id", "role_id", "role_kind", "subject_id", "subject_kind")
           VALUES ($1, $2::uuid, 'identity_admin', $3, $4)"#,
    )
    .bind(Uuid::now_v7())
    .bind(IDENTITY_ADMIN)
    .bind(id)
    .bind(kind)
    .execute(pool)
    .await
    .unwrap();
    id
}

/// How many rows anywhere in the schema are keyed by `id`.
async fn rows_of(pool: &PgPool, id: Uuid) -> i64 {
    sqlx::query_scalar::<_, i64>(
        r#"SELECT (SELECT count(*) FROM "membership"."subject" WHERE "id" = $1)
                + (SELECT count(*) FROM "membership"."member" WHERE "id" = $1)
                + (SELECT count(*) FROM "membership"."service_account" WHERE "id" = $1)
                + (SELECT count(*) FROM "membership"."contact_address" WHERE "member_id" = $1)
                + (SELECT count(*) FROM "membership"."group_membership" WHERE "subject_id" = $1)
                + (SELECT count(*) FROM "membership"."group_role_grant" WHERE "subject_id" = $1)
                + (SELECT count(*) FROM "membership"."organization_role_grant"
                   WHERE "subject_id" = $1)"#,
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn purges_tombstones_past_the_delay(pool: PgPool) {
    let redis = redis().await;
    // The default config is stored nowhere, so the job uses it.
    let job = PurgeDeletedSubjects::new(
        membership_db(Db::new(PgSource::new(pool.clone())), redis.clone()),
        ConfigLoader::new(Db::new(PgSource::new(pool.clone())), redis),
        publisher().await,
    );
    let delay = i32::try_from(MembershipConfig::default().purge_after_days).unwrap();

    let team = uuid::Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO "membership"."group" ("id", "slug", "name") VALUES ($1, 'team', 'Team')"#,
    )
    .bind(team)
    .execute(&pool)
    .await
    .unwrap();
    let old_member = subject(&pool, "member", "old", Some(delay + 10), team).await;
    let recent_member = subject(&pool, "member", "recent", Some(1), team).await;
    let live_member = subject(&pool, "member", "live", None, team).await;
    let old_account = subject(&pool, "service_account", "old-bot", Some(delay + 10), team).await;
    let recent_account = subject(&pool, "service_account", "recent-bot", Some(1), team).await;
    let live_account = subject(&pool, "service_account", "live-bot", None, team).await;
    // Subject, member, contact address, membership and two grants; a
    // service account has no contact address.
    let member_rows = 6;
    let account_rows = 5;

    let tick = |run, at| CronTick { run, fired_at: at };
    // Twenty days ago, even the oldest tombstone was still restorable.
    job.process(tick(0, SystemTime::now() - 20 * DAY))
        .await
        .unwrap();
    assert_eq!(rows_of(&pool, old_member).await, member_rows);
    assert_eq!(rows_of(&pool, old_account).await, account_rows);

    job.process(tick(1, SystemTime::now())).await.unwrap();
    assert_eq!(rows_of(&pool, old_member).await, 0);
    assert_eq!(rows_of(&pool, old_account).await, 0);
    assert_eq!(rows_of(&pool, recent_member).await, member_rows);
    assert_eq!(rows_of(&pool, live_member).await, member_rows);
    assert_eq!(rows_of(&pool, recent_account).await, account_rows);
    assert_eq!(rows_of(&pool, live_account).await, account_rows);
}
