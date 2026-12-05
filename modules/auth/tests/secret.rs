//! Service-account secrets: issuing, verifying, expiry, rotation and
//! revocation.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database),
//! Redis (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy
//! (`IGGY_URL`).

use auth::permissions::WriteServiceAccountSecrets;
use auth::services::secret::{
    CreateSecret, IssuedSecret, ListSecrets, RevokeSecret, RotateSecret,
    ServiceAccountSecretService, VerifySecret,
};
use auth::utils::name::VALID_CREDENTIAL_NAME;
use base::Error;
use base::entities::redis::RedisDb;
use kanau::processor::Processor;
use membership::entities::db::service_account::ServiceAccountId;
use membership::services::access::{Allowed, Guard, ServiceAccountObject};
use membership::services::resolver::PermissionResolver;
use rebac::{Access, Action, AuthMethod, Caller, Scope, Subject};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::deps::iggy::prelude::{Client, IggyClient};
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::{CheckOrder, prove};

const IDENTITY_ADMIN_ROLE: &str = "00000000-0000-7000-8000-000000000002";
const GROUP_MAINTAINER_ROLE: &str = "00000000-0000-7000-8000-000000000003";

type Write = Allowed<WriteServiceAccountSecrets, ServiceAccountObject>;
type Read = Allowed<auth::permissions::ReadServiceAccountSecrets, ServiceAccountObject>;

struct Env {
    pool: PgPool,
    resolver: PermissionResolver,
    secrets: ServiceAccountSecretService,
    /// An identity admin: may manage every account's secrets.
    admin: Uuid,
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
    let iggy = IggyClient::from_connection_string(
        &std::env::var("IGGY_URL").unwrap_or_else(|_| "iggy://iggy:iggy@127.0.0.1:8090".into()),
    )
    .unwrap();
    iggy.connect().await.unwrap();
    let publisher = Publisher::new(
        Arc::new(iggy),
        &std::env::var("IGGY_STREAM").unwrap_or_else(|_| "airi".into()),
    )
    .unwrap();
    let resolver = PermissionResolver::new(Db::new(PgSource::new(pool.clone())), redis.clone());
    seed_permissions(&pool).await;
    let admin = seed_admin(&pool).await;
    Env {
        secrets: ServiceAccountSecretService::new(
            Db::new(PgSource::new(pool.clone())),
            redis,
            publisher,
        ),
        resolver,
        pool,
        admin,
    }
}

/// Every permission of `membership` and `auth`, held by the built-in roles
/// as `manage-tool permissions sync` sets them up.
async fn seed_permissions(pool: &PgPool) {
    for spec in membership::permissions::PERMISSIONS
        .iter()
        .chain(auth::permissions::PERMISSIONS)
    {
        let (scope, role) = match spec.scope {
            Scope::Organization => ("organization", IDENTITY_ADMIN_ROLE),
            Scope::Group => ("group", GROUP_MAINTAINER_ROLE),
        };
        let access = match spec.access {
            Access::Read => "read",
            Access::Write => "write",
        };
        sqlx::query(
            r#"INSERT INTO "membership"."permission" ("name", "scope", "access", "description")
               VALUES ($1, $2, $3, $4)"#,
        )
        .bind(spec.name)
        .bind(scope)
        .bind(access)
        .bind(spec.description)
        .execute(pool)
        .await
        .unwrap();
        sqlx::query(
            r#"INSERT INTO "membership"."role_permission"
                   ("role_id", "permission_name", "scope", "role_kind")
               SELECT "id", $2, "scope", "kind" FROM "membership"."role" WHERE "id" = $1::uuid"#,
        )
        .bind(role)
        .bind(spec.name)
        .execute(pool)
        .await
        .unwrap();
    }
}

/// An active member holding the identity admin role.
async fn seed_admin(pool: &PgPool) -> Uuid {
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

/// An active service account named `username`.
async fn seed_account(pool: &PgPool, username: &str) -> ServiceAccountId {
    let id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO "membership"."subject" ("id", "kind") VALUES ($1, 'service_account')"#,
    )
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."service_account" ("id", "state", "username", "display_name")
           VALUES ($1, 'active', $2, $2)"#,
    )
    .bind(id)
    .bind(username)
    .execute(pool)
    .await
    .unwrap();
    ServiceAccountId(id)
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

/// The admin's guard on `account`, as a handler proves it.
async fn guard<P>(env: &Env, account: ServiceAccountId) -> Guard<ServiceAccountObject, P>
where
    P: wakuwaku::proof::Predicate<Action<ServiceAccountObject>, Ctx = PermissionResolver>,
{
    prove::<_, P>(
        Action::new(caller(env.admin), ServiceAccountObject(account)),
        &env.resolver,
        CheckOrder::Sequential,
    )
    .await
    .unwrap()
}

async fn issue(env: &Env, account: ServiceAccountId) -> IssuedSecret {
    env.secrets
        .process(CreateSecret {
            guard: guard::<Write>(env, account).await,
            name: VALID_CREDENTIAL_NAME.prove("ci".to_owned()).unwrap(),
            expires_at: None,
        })
        .await
        .unwrap()
}

/// The account `value` verifies as, if any.
async fn verify(env: &Env, value: &str) -> Option<ServiceAccountId> {
    env.secrets
        .process(VerifySecret {
            value: value.to_owned(),
        })
        .await
        .unwrap()
        .map(|secret| secret.service_account)
}

async fn rotate(env: &Env, account: ServiceAccountId, secret: Uuid, overlap: u64) -> IssuedSecret {
    env.secrets
        .process(RotateSecret {
            guard: guard::<Write>(env, account).await,
            secret,
            overlap: Duration::from_secs(overlap),
            expires_at: None,
        })
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_issued_secret_verifies_and_records_its_use(pool: PgPool) {
    let env = env(pool).await;
    let account = seed_account(&env.pool, "ci-bot").await;
    let issued = issue(&env, account).await;
    assert!(issued.value.starts_with("svc_"));
    assert_eq!(issued.secret.last_used_at, None);

    assert_eq!(verify(&env, &issued.value).await, Some(account));

    let listed = env
        .secrets
        .process(ListSecrets {
            guard: guard::<Read>(&env, account).await,
        })
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, issued.secret.id);
    assert!(listed[0].last_used_at.is_some());
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_expired_secret_does_not_verify(pool: PgPool) {
    let env = env(pool).await;
    let account = seed_account(&env.pool, "ci-bot").await;
    let issued = issue(&env, account).await;
    sqlx::query(
        r#"UPDATE "auth"."service_account_secret"
           SET "expires_at" = (now() AT TIME ZONE 'UTC') - interval '1 minute'
           WHERE "id" = $1"#,
    )
    .bind(issued.secret.id)
    .execute(&env.pool)
    .await
    .unwrap();
    assert_eq!(verify(&env, &issued.value).await, None);
}

#[sqlx::test(migrations = "../../migrations")]
async fn rotation_without_overlap_replaces_the_secret(pool: PgPool) {
    let env = env(pool).await;
    let account = seed_account(&env.pool, "ci-bot").await;
    let old = issue(&env, account).await;
    // Cached: the rotation must drop it.
    assert_eq!(verify(&env, &old.value).await, Some(account));

    let new = rotate(&env, account, old.secret.id, 0).await;
    assert_eq!(new.secret.name, "ci");
    assert_ne!(new.secret.id, old.secret.id);
    assert_eq!(verify(&env, &old.value).await, None);
    assert_eq!(verify(&env, &new.value).await, Some(account));
}

#[sqlx::test(migrations = "../../migrations")]
async fn rotation_with_overlap_keeps_both_for_a_while(pool: PgPool) {
    let env = env(pool).await;
    let account = seed_account(&env.pool, "ci-bot").await;
    let old = issue(&env, account).await;
    let new = rotate(&env, account, old.secret.id, 3600).await;
    assert_eq!(verify(&env, &old.value).await, Some(account));
    assert_eq!(verify(&env, &new.value).await, Some(account));

    let old_expiry: PrimitiveDateTime = sqlx::query_scalar(
        r#"SELECT "expires_at" FROM "auth"."service_account_secret" WHERE "id" = $1"#,
    )
    .bind(old.secret.id)
    .fetch_one(&env.pool)
    .await
    .unwrap();
    let in_an_hour = time::OffsetDateTime::now_utc() + time::Duration::hours(1);
    let in_an_hour = PrimitiveDateTime::new(in_an_hour.date(), in_an_hour.time());
    assert!((old_expiry - in_an_hour).abs() < time::Duration::minutes(1));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_revoked_secret_does_not_verify_and_accounts_are_separate(pool: PgPool) {
    let env = env(pool).await;
    let account = seed_account(&env.pool, "ci-bot").await;
    let other = seed_account(&env.pool, "other-bot").await;
    let issued = issue(&env, account).await;
    assert_eq!(verify(&env, &issued.value).await, Some(account));

    let through_other = env
        .secrets
        .process(RevokeSecret {
            guard: guard::<Write>(&env, other).await,
            secret: issued.secret.id,
        })
        .await;
    assert!(matches!(through_other, Err(Error::NotFound)));
    assert_eq!(verify(&env, &issued.value).await, Some(account));

    env.secrets
        .process(RevokeSecret {
            guard: guard::<Write>(&env, account).await,
            secret: issued.secret.id,
        })
        .await
        .unwrap();
    assert_eq!(verify(&env, &issued.value).await, None);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_secret_for_an_unknown_account_is_not_found(pool: PgPool) {
    let env = env(pool).await;
    let created = env
        .secrets
        .process(CreateSecret {
            guard: guard::<Write>(&env, ServiceAccountId(Uuid::now_v7())).await,
            name: VALID_CREDENTIAL_NAME.prove("ci".to_owned()).unwrap(),
            expires_at: None,
        })
        .await;
    assert!(matches!(created, Err(Error::NotFound)));
}
