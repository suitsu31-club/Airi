//! Signing keys: the first active key under concurrency, and a whole
//! rotation from a pending key to a retired one.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database) and
//! Redis (`REDIS_URL`, default `redis://127.0.0.1:6379`). The configuration
//! keeps its defaults: Redis is shared by every test database.

use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use connection::entities::db::signing_key::SigningKeyState;
use connection::permissions::WriteSigningKeys;
use connection::services::signing_key::{
    ActiveSigningKey, PublishedSigningKeys, RotateSigningKeys, SigningKeyService,
    StartSigningKeyRotation,
};
use kanau::processor::Processor;
use membership::services::access::Allowed;
use membership::services::authz_cache::membership_db;
use membership::services::permission_sync::{PermissionSyncService, SyncPermissions};
use membership::services::resolver::PermissionResolver;
use rebac::{Action, AuthMethod, Caller, Organization, Subject};
use sqlx::PgPool;
use std::time::SystemTime;
use time::{Duration, PrimitiveDateTime};
use uuid::Uuid;
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadOnly, ReadWrite};
use wakuwaku::proof::{CheckOrder, prove};

const IDENTITY_ADMIN_ROLE: &str = "00000000-0000-7000-8000-000000000002";

struct Env {
    pool: PgPool,
    resolver: PermissionResolver,
    keys: SigningKeyService,
}

async fn env(pool: PgPool) -> Env {
    let connection = redis::Client::open(
        std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379".into()),
    )
    .unwrap()
    .get_connection_manager()
    .await
    .unwrap();
    let redis: RedisDb<ReadWrite> = Db::new(RedisSource::new(connection));
    let resolver = PermissionResolver::new(
        Db::<PgSource, ReadOnly>::new(PgSource::new(pool.clone())),
        redis.clone(),
    );
    PermissionSyncService::new(membership_db(
        Db::new(PgSource::new(pool.clone())),
        redis.clone(),
    ))
    .process(SyncPermissions {
        specs: membership::permissions::PERMISSIONS
            .iter()
            .chain(connection::permissions::PERMISSIONS)
            .copied()
            .collect(),
    })
    .await
    .unwrap();
    let config = ConfigLoader::new(Db::new(PgSource::new(pool.clone())), redis.clone());
    Env {
        keys: SigningKeyService::new(Db::new(PgSource::new(pool.clone())), redis, config),
        resolver,
        pool,
    }
}

/// An active member holding the identity admin role.
async fn admin(pool: &PgPool) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO "membership"."subject" ("id", "kind") VALUES ($1, 'member')"#)
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."member" ("id", "state", "username", "display_name")
           VALUES ($1, 'active', 'admin', 'admin')"#,
    )
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."organization_role_grant"
               ("id", "role_id", "role_kind", "subject_id", "subject_kind")
           SELECT $1, "id", "kind", $3, 'member' FROM "membership"."role" WHERE "id" = $2::uuid"#,
    )
    .bind(Uuid::now_v7())
    .bind(IDENTITY_ADMIN_ROLE)
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    id
}

#[allow(clippy::disallowed_methods)]
fn caller(member: Uuid) -> Caller {
    Caller::new(
        Subject::Member(member),
        Uuid::now_v7(),
        SystemTime::now(),
        vec![AuthMethod::Passkey],
    )
}

/// The state, retire time and whether a private key is kept, of key `id`.
async fn row(pool: &PgPool, id: Uuid) -> (String, Option<PrimitiveDateTime>, bool) {
    sqlx::query_as(
        r#"SELECT "state", "retire_at", "private_key" IS NOT NULL
           FROM "connection"."signing_key" WHERE "id" = $1"#,
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_first_uses_share_one_active_key(pool: PgPool) {
    let env = env(pool).await;
    let (a, b) = tokio::join!(
        env.keys.process(ActiveSigningKey),
        env.keys.process(ActiveSigningKey)
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(a.id, b.id);
    let (count,): (i64,) = sqlx::query_as(
        r#"SELECT count(*) FROM "connection"."signing_key" WHERE "state" = 'active'"#,
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_rotation_publishes_promotes_and_retires(pool: PgPool) {
    let env = env(pool).await;
    let old = env.keys.process(ActiveSigningKey).await.unwrap().id;

    let guard = prove::<_, Allowed<WriteSigningKeys, Organization>>(
        Action::new(caller(admin(&env.pool).await), Organization),
        &env.resolver,
        CheckOrder::Sequential,
    )
    .await
    .unwrap();
    let pending = env
        .keys
        .process(StartSigningKeyRotation { guard })
        .await
        .unwrap();
    assert_eq!(pending.state, SigningKeyState::Pending);
    // The default delay: one hour.
    assert_eq!(
        pending.activates_at,
        Some(pending.created_at + Duration::hours(1))
    );
    let published: Vec<String> = env
        .keys
        .process(PublishedSigningKeys)
        .await
        .unwrap()
        .into_iter()
        .map(|jwk| jwk.kid)
        .collect();
    assert_eq!(published, [old.to_string(), pending.id.to_string()]);

    // Nothing is due before the delay has passed.
    let early = pending.created_at + Duration::minutes(59);
    assert!(
        !env.keys
            .process(RotateSigningKeys { now: early })
            .await
            .unwrap()
    );

    let now = pending.created_at + Duration::seconds(3601);
    assert!(env.keys.process(RotateSigningKeys { now }).await.unwrap());
    assert_eq!(
        env.keys.process(ActiveSigningKey).await.unwrap().id,
        pending.id
    );
    let retire_at = now + Duration::seconds(86_400);
    assert_eq!(
        row(&env.pool, old).await,
        ("retiring".to_owned(), Some(retire_at), true)
    );

    assert!(
        env.keys
            .process(RotateSigningKeys { now: retire_at })
            .await
            .unwrap()
    );
    assert_eq!(
        row(&env.pool, old).await,
        ("retired".to_owned(), Some(retire_at), false)
    );
    let published: Vec<String> = env
        .keys
        .process(PublishedSigningKeys)
        .await
        .unwrap()
        .into_iter()
        .map(|jwk| jwk.kid)
        .collect();
    assert_eq!(published, [pending.id.to_string()]);
}
