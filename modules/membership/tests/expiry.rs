//! The expiry job deletes memberships and grants whose window closed, with
//! the group grants of an expired membership, drops the cached permissions
//! of the subjects they reached, and leaves open rows alone.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`; `IGGY_STREAM`, default `airi`,
//! with the `membership_*` topics provisioned).

use base::entities::redis::RedisDb;
use kanau::processor::Processor;
use membership::entities::db::subject::SubjectId;
use membership::entities::redis::authz::SUBJECT_AUTHZ;
use membership::hooks::expiry::ExpireWindows;
use membership::services::authz_cache::membership_db;
use membership::services::resolver::PermissionResolver;
use rebac::Subject;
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

async fn member(pool: &PgPool, username: &str) -> Uuid {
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
    id
}

async fn group(pool: &PgPool, slug: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO "membership"."group" ("id", "slug", "name") VALUES ($1, $2, $2)"#)
        .bind(id)
        .bind(slug)
        .execute(pool)
        .await
        .unwrap();
    id
}

/// A membership open until `until_hours` from now, or open-ended.
async fn join(pool: &PgPool, group: Uuid, subject: Uuid, until_hours: Option<i32>) {
    sqlx::query(
        r#"INSERT INTO "membership"."group_membership" ("group_id", "subject_id", "valid_until")
           VALUES ($1, $2, (now() AT TIME ZONE 'UTC') + make_interval(hours => $3))"#,
    )
    .bind(group)
    .bind(subject)
    .bind(until_hours)
    .execute(pool)
    .await
    .unwrap();
}

async fn group_grant(pool: &PgPool, group: Uuid, subject: Uuid) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO "membership"."group_role_grant" ("id", "role_id", "group_id", "subject_id")
           VALUES ($1, $2::uuid, $3, $4)"#,
    )
    .bind(id)
    .bind(GROUP_MAINTAINER)
    .bind(group)
    .bind(subject)
    .execute(pool)
    .await
    .unwrap();
    id
}

/// An identity-admin grant to a member or a group, open until
/// `until_hours` from now, or open-ended.
async fn organization_grant(
    pool: &PgPool,
    member: Option<Uuid>,
    group: Option<Uuid>,
    until_hours: Option<i32>,
) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO "membership"."organization_role_grant"
               ("id", "role_id", "role_kind", "subject_id", "subject_kind", "group_id", "valid_until")
           VALUES ($1, $2::uuid, 'identity_admin', $3,
                   CASE WHEN $3::uuid IS NULL THEN NULL ELSE 'member' END, $4,
                   (now() AT TIME ZONE 'UTC') + make_interval(hours => $5))"#,
    )
    .bind(id)
    .bind(IDENTITY_ADMIN)
    .bind(member)
    .bind(group)
    .bind(until_hours)
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn exists(pool: &PgPool, sql: &'static str, id: Uuid) -> bool {
    sqlx::query_scalar::<_, bool>(sql)
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn membership_exists(pool: &PgPool, group: Uuid, subject: Uuid) -> bool {
    sqlx::query_scalar::<_, bool>(
        r#"SELECT EXISTS (SELECT 1 FROM "membership"."group_membership"
                          WHERE "group_id" = $1 AND "subject_id" = $2)"#,
    )
    .bind(group)
    .bind(subject)
    .fetch_one(pool)
    .await
    .unwrap()
}

const GROUP_GRANT_EXISTS: &str =
    r#"SELECT EXISTS (SELECT 1 FROM "membership"."group_role_grant" WHERE "id" = $1)"#;
const ORGANIZATION_GRANT_EXISTS: &str =
    r#"SELECT EXISTS (SELECT 1 FROM "membership"."organization_role_grant" WHERE "id" = $1)"#;

async fn row_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar::<_, i64>(
        r#"SELECT (SELECT count(*) FROM "membership"."group_membership")
                + (SELECT count(*) FROM "membership"."group_role_grant")
                + (SELECT count(*) FROM "membership"."organization_role_grant")"#,
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn deletes_closed_windows_and_drops_their_cache(pool: PgPool) {
    let redis = redis().await;
    let job = ExpireWindows::new(
        membership_db(Db::new(PgSource::new(pool.clone())), redis.clone()),
        redis.clone(),
        publisher().await,
    );
    let resolver = PermissionResolver::new(Db::new(PgSource::new(pool.clone())), redis.clone());

    let team = group(&pool, "team").await;
    // Its membership closes in an hour; its maintainer grant there goes
    // with it.
    let leaving = member(&pool, "leaving").await;
    join(&pool, team, leaving, Some(1)).await;
    let leaving_grant = group_grant(&pool, team, leaving).await;
    // Its identity-admin grant closes in an hour.
    let temporary = member(&pool, "temporary").await;
    let temporary_grant = organization_grant(&pool, Some(temporary), None, Some(1)).await;
    // A grant held by the group closes in an hour too.
    let team_grant = organization_grant(&pool, None, Some(team), Some(1)).await;
    // Still open after the tick.
    let staying = member(&pool, "staying").await;
    join(&pool, team, staying, Some(10)).await;
    let staying_grant = group_grant(&pool, team, staying).await;
    let permanent_grant = organization_grant(&pool, Some(staying), None, None).await;

    // Cache the permissions the expiry will change.
    for id in [leaving, temporary, staying] {
        resolver
            .authz(Subject::Member(id), SystemTime::now())
            .await
            .unwrap();
        assert!(
            redis
                .process(SUBJECT_AUTHZ.get(&SubjectId(id)))
                .await
                .unwrap()
                .is_some()
        );
    }

    let tick = |run, after| CronTick {
        run,
        fired_at: SystemTime::now() + after,
    };
    // Every window is still open: nothing goes.
    let before = row_count(&pool).await;
    job.process(tick(0, Duration::ZERO)).await.unwrap();
    assert_eq!(row_count(&pool).await, before);

    let later = Duration::from_secs(2 * 3600);
    job.process(tick(1, later)).await.unwrap();

    assert!(!membership_exists(&pool, team, leaving).await);
    assert!(!exists(&pool, GROUP_GRANT_EXISTS, leaving_grant).await);
    assert!(!exists(&pool, ORGANIZATION_GRANT_EXISTS, temporary_grant).await);
    assert!(!exists(&pool, ORGANIZATION_GRANT_EXISTS, team_grant).await);
    assert!(membership_exists(&pool, team, staying).await);
    assert!(exists(&pool, GROUP_GRANT_EXISTS, staying_grant).await);
    assert!(exists(&pool, ORGANIZATION_GRANT_EXISTS, permanent_grant).await);

    // Every subject the deleted rows reached lost its cache entry: `staying`
    // through the grant on its group.
    for id in [leaving, temporary, staying] {
        assert!(
            redis
                .process(SUBJECT_AUTHZ.get(&SubjectId(id)))
                .await
                .unwrap()
                .is_none()
        );
    }

    let remaining = row_count(&pool).await;
    job.process(tick(2, later)).await.unwrap();
    assert_eq!(row_count(&pool).await, remaining);
}
