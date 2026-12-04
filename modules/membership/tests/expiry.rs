//! The expiry job deletes memberships and grants whose window closed, with
//! the group grants of an expired membership, drops the cached permissions
//! of the subjects they reached, and leaves open rows alone. The
//! expiry-notice job announces each window entering the notice period once
//! per end.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`; `IGGY_STREAM`, default `airi`,
//! with the `membership_*` topics provisioned).

use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use kanau::processor::Processor;
use membership::entities::db::expiry::{
    ExpiringGroupMemberships, ExpiringGroupRoleGrants, ExpiringOrganizationRoleGrants,
};
use membership::entities::db::subject::SubjectId;
use membership::entities::redis::authz::SUBJECT_AUTHZ;
use membership::hooks::expiry::{AnnounceExpiringWindows, ExpireWindows};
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

/// A membership open from `from_hours` until `until_hours` from now; `None`
/// leaves that side open.
async fn join(
    pool: &PgPool,
    group: Uuid,
    subject: Uuid,
    from_hours: Option<i32>,
    until_hours: Option<i32>,
) {
    sqlx::query(
        r#"INSERT INTO "membership"."group_membership"
               ("group_id", "subject_id", "valid_from", "valid_until")
           VALUES ($1, $2, (now() AT TIME ZONE 'UTC') + make_interval(hours => $3),
                   (now() AT TIME ZONE 'UTC') + make_interval(hours => $4))"#,
    )
    .bind(group)
    .bind(subject)
    .bind(from_hours)
    .bind(until_hours)
    .execute(pool)
    .await
    .unwrap();
}

/// A group-maintainer grant open until `until_hours` from now, or
/// open-ended.
async fn group_grant(pool: &PgPool, group: Uuid, subject: Uuid, until_hours: Option<i32>) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO "membership"."group_role_grant"
               ("id", "role_id", "group_id", "subject_id", "valid_until")
           VALUES ($1, $2::uuid, $3, $4,
                   (now() AT TIME ZONE 'UTC') + make_interval(hours => $5))"#,
    )
    .bind(id)
    .bind(GROUP_MAINTAINER)
    .bind(group)
    .bind(subject)
    .bind(until_hours)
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

/// Whether the membership was announced at its current end.
async fn membership_noticed(pool: &PgPool, group: Uuid, subject: Uuid) -> bool {
    sqlx::query_scalar::<_, bool>(
        r#"SELECT "noticed_valid_until" IS NOT NULL
                  AND "noticed_valid_until" = "valid_until"
           FROM "membership"."group_membership"
           WHERE "group_id" = $1 AND "subject_id" = $2"#,
    )
    .bind(group)
    .bind(subject)
    .fetch_one(pool)
    .await
    .unwrap()
}

const GROUP_GRANT_NOTICED: &str = r#"SELECT "noticed_valid_until" IS NOT NULL
           AND "noticed_valid_until" = "valid_until"
       FROM "membership"."group_role_grant" WHERE "id" = $1"#;
const ORGANIZATION_GRANT_NOTICED: &str = r#"SELECT "noticed_valid_until" IS NOT NULL
           AND "noticed_valid_until" = "valid_until"
       FROM "membership"."organization_role_grant" WHERE "id" = $1"#;

/// Whether any window is due for a notice at `now` with the default
/// notice period.
async fn any_due(pool: &PgPool, now: SystemTime) -> bool {
    let db: Db<PgSource, ReadWrite> = Db::new(PgSource::new(pool.clone()));
    let utc = |at: SystemTime| {
        let at = time::OffsetDateTime::from(at);
        time::PrimitiveDateTime::new(at.date(), at.time())
    };
    let (now, ends_by) = (utc(now), utc(now + Duration::from_secs(7 * 86_400)));
    !db.process(ExpiringGroupMemberships { now, ends_by })
        .await
        .unwrap()
        .is_empty()
        || !db
            .process(ExpiringGroupRoleGrants { now, ends_by })
            .await
            .unwrap()
            .is_empty()
        || !db
            .process(ExpiringOrganizationRoleGrants { now, ends_by })
            .await
            .unwrap()
            .is_empty()
}

#[sqlx::test(migrations = "../../migrations")]
async fn announces_each_window_end_once(pool: PgPool) {
    let redis = redis().await;
    let job = AnnounceExpiringWindows::new(
        Db::new(PgSource::new(pool.clone())),
        redis.clone(),
        ConfigLoader::new(Db::new(PgSource::new(pool.clone())), redis),
        publisher().await,
    );
    let hours = |hours: u64| Duration::from_secs(hours * 3600);
    let start = SystemTime::now();
    let tick = |run, after| CronTick {
        run,
        fired_at: start + after,
    };

    let team = group(&pool, "team").await;
    // Ends in two days, inside the default seven: due. Its grant there ends
    // after it, so goes with the membership: not due.
    let ending = member(&pool, "ending").await;
    join(&pool, team, ending, None, Some(48)).await;
    let ending_grant = group_grant(&pool, team, ending, Some(72)).await;
    // An open-ended membership whose grant ends in two days: the grant is
    // due.
    let staying = member(&pool, "staying").await;
    join(&pool, team, staying, None, None).await;
    let staying_grant = group_grant(&pool, team, staying, Some(48)).await;
    // Ends in ten days: not due yet.
    let later = member(&pool, "later").await;
    join(&pool, team, later, None, Some(240)).await;
    // Opens tomorrow: not due until it opens.
    let upcoming = member(&pool, "upcoming").await;
    join(&pool, team, upcoming, Some(24), Some(72)).await;
    // Already closed, left for the expiry job: never due.
    let lapsed = member(&pool, "lapsed").await;
    join(&pool, team, lapsed, None, Some(-1)).await;
    // Organization grants to a member and to the group, ending in two days.
    let temporary = member(&pool, "temporary").await;
    let temporary_grant = organization_grant(&pool, Some(temporary), None, Some(48)).await;
    let team_grant = organization_grant(&pool, None, Some(team), Some(48)).await;

    job.process(tick(0, Duration::ZERO)).await.unwrap();

    assert!(membership_noticed(&pool, team, ending).await);
    assert!(!exists(&pool, GROUP_GRANT_NOTICED, ending_grant).await);
    assert!(exists(&pool, GROUP_GRANT_NOTICED, staying_grant).await);
    assert!(!membership_noticed(&pool, team, later).await);
    assert!(!membership_noticed(&pool, team, upcoming).await);
    assert!(!membership_noticed(&pool, team, lapsed).await);
    assert!(exists(&pool, ORGANIZATION_GRANT_NOTICED, temporary_grant).await);
    assert!(exists(&pool, ORGANIZATION_GRANT_NOTICED, team_grant).await);
    // Nothing is left to announce at the same moment.
    assert!(!any_due(&pool, start).await);

    // Extending the membership makes its new end due, and its grant, which
    // now ends first, too.
    sqlx::query(
        r#"UPDATE "membership"."group_membership"
           SET "valid_until" = "valid_until" + interval '2 days'
           WHERE "group_id" = $1 AND "subject_id" = $2"#,
    )
    .bind(team)
    .bind(ending)
    .execute(&pool)
    .await
    .unwrap();
    assert!(!membership_noticed(&pool, team, ending).await);
    assert!(any_due(&pool, start).await);

    // A day later the upcoming membership has opened.
    job.process(tick(1, hours(25))).await.unwrap();
    assert!(membership_noticed(&pool, team, ending).await);
    assert!(exists(&pool, GROUP_GRANT_NOTICED, ending_grant).await);
    assert!(membership_noticed(&pool, team, upcoming).await);
    assert!(!membership_noticed(&pool, team, later).await);
    assert!(!any_due(&pool, start + hours(25)).await);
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
    join(&pool, team, leaving, None, Some(1)).await;
    let leaving_grant = group_grant(&pool, team, leaving, None).await;
    // Its identity-admin grant closes in an hour.
    let temporary = member(&pool, "temporary").await;
    let temporary_grant = organization_grant(&pool, Some(temporary), None, Some(1)).await;
    // A grant held by the group closes in an hour too.
    let team_grant = organization_grant(&pool, None, Some(team), Some(1)).await;
    // Still open after the tick.
    let staying = member(&pool, "staying").await;
    join(&pool, team, staying, None, Some(10)).await;
    let staying_grant = group_grant(&pool, team, staying, None).await;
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
