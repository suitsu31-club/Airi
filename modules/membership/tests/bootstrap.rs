//! The first administrator: created invited and holding root, once, unless
//! forced; a root holder that is suspended or deleted doesn't count.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`, with the stream `IGGY_STREAM`,
//! default `airi`, and the `membership_member` and `membership_grant`
//! topics provisioned).

use base::Error;
use base::services::config::ConfigLoader;
use kanau::processor::Processor;
use membership::services::authz_cache::membership_db;
use membership::services::bootstrap::{
    BootstrapError, BootstrapService, CreateAdministrator, CreatedAdministrator,
};
use membership::utils::text::{VALID_DISPLAY_NAME, VALID_USERNAME};
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;
use wakuwaku::deps::iggy::prelude::{Client, IggyClient};
use wakuwaku::entity::Db;
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::iggy::Publisher;

const ROOT_ROLE: &str = "00000000-0000-7000-8000-000000000001";
const IDENTITY_ADMIN_ROLE: &str = "00000000-0000-7000-8000-000000000002";

struct Env {
    pool: PgPool,
    bootstrap: BootstrapService,
}

async fn env(pool: PgPool) -> Env {
    let connection = redis::Client::open(
        std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379".into()),
    )
    .unwrap()
    .get_connection_manager()
    .await
    .unwrap();
    let redis = Db::new(RedisSource::new(connection));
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
    let config = ConfigLoader::new(Db::new(PgSource::new(pool.clone())), redis.clone());
    let db = membership_db(Db::new(PgSource::new(pool.clone())), redis);
    Env {
        bootstrap: BootstrapService::new(db, publisher, config),
        pool,
    }
}

/// A username no other test run used.
fn username() -> String {
    format!("u{}", Uuid::new_v4().simple())
}

/// A member in `state` named `username`.
async fn seed_member(pool: &PgPool, username: &str, state: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO "membership"."subject" ("id", "kind") VALUES ($1, 'member')"#)
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."member" ("id", "state", "username", "display_name", "deleted_at")
           VALUES ($1, $2, $3, $3,
                   CASE WHEN $2 = 'deleted' THEN now() AT TIME ZONE 'UTC' END)"#,
    )
    .bind(id)
    .bind(state)
    .bind(username)
    .execute(pool)
    .await
    .unwrap();
    id
}

/// Grant the built-in organization role `role` to the member.
async fn grant(pool: &PgPool, member: Uuid, role: &str) {
    sqlx::query(
        r#"INSERT INTO "membership"."organization_role_grant"
               ("id", "role_id", "role_kind", "subject_id", "subject_kind")
           SELECT $1, "id", "kind", $3, 'member' FROM "membership"."role" WHERE "id" = $2::uuid"#,
    )
    .bind(Uuid::now_v7())
    .bind(role)
    .bind(member)
    .execute(pool)
    .await
    .unwrap();
}

impl Env {
    async fn create(
        &self,
        username: &str,
        force: bool,
    ) -> Result<CreatedAdministrator, BootstrapError> {
        self.bootstrap
            .process(CreateAdministrator {
                username: VALID_USERNAME.prove(username.to_owned()).unwrap(),
                display_name: Some(VALID_DISPLAY_NAME.prove("Admin".to_owned()).unwrap()),
                force,
            })
            .await
    }

    /// The member's state, username, and the kinds of the roles it holds.
    async fn member(&self, id: Uuid) -> (String, String, Vec<String>) {
        let (state, username): (String, String) = sqlx::query_as(
            r#"SELECT "state", "username" FROM "membership"."member" WHERE "id" = $1"#,
        )
        .bind(id)
        .fetch_one(&self.pool)
        .await
        .unwrap();
        let roles = sqlx::query_scalar(
            r#"SELECT "role_kind" FROM "membership"."organization_role_grant"
               WHERE "subject_id" = $1"#,
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
        .unwrap();
        (state, username, roles)
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_first_administrator_is_invited_and_holds_root(pool: PgPool) {
    let env = env(pool).await;
    let name = username();
    let created = env.create(&name, false).await.unwrap();
    assert_eq!(
        env.member(created.member.subject().0).await,
        ("invited".to_owned(), name, vec!["root".to_owned()])
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn another_is_refused_unless_forced(pool: PgPool) {
    let env = env(pool).await;
    env.create(&username(), false).await.unwrap();
    assert!(matches!(
        env.create(&username(), false).await,
        Err(BootstrapError::RootHeld(1))
    ));

    let forced = env.create(&username(), true).await.unwrap();
    assert_eq!(
        env.member(forced.member.subject().0).await.2,
        vec!["root".to_owned()]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_active_root_holder_refuses_it(pool: PgPool) {
    let env = env(pool).await;
    let holder = seed_member(&env.pool, &username(), "active").await;
    grant(&env.pool, holder, ROOT_ROLE).await;
    assert!(matches!(
        env.create(&username(), false).await,
        Err(BootstrapError::RootHeld(1))
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_present_root_holders_refuse_it(pool: PgPool) {
    let env = env(pool).await;
    for state in ["suspended", "deleted"] {
        let holder = seed_member(&env.pool, &username(), state).await;
        grant(&env.pool, holder, ROOT_ROLE).await;
    }
    let admin = seed_member(&env.pool, &username(), "active").await;
    grant(&env.pool, admin, IDENTITY_ADMIN_ROLE).await;

    env.create(&username(), false).await.unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_taken_username_creates_nobody(pool: PgPool) {
    let env = env(pool).await;
    let name = username();
    seed_member(&env.pool, &name, "active").await;
    assert!(matches!(
        env.create(&name, false).await,
        Err(BootstrapError::Failed(Error::InvalidInput))
    ));
    env.create(&username(), false).await.unwrap();
}
