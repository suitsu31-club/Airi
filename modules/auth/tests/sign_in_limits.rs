//! `@auth/fail_to_ban` decides how many failures lock an identifier, and
//! whether any does.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`; every failure is recorded in
//! the audit log).
//!
//! The only test of this file, in a file of its own: the setting is cached
//! in Redis, which every test database shares, and test files run one after
//! another. It puts the default back before it asserts anything.

use auth::config::FailToBanConfig;
use auth::services::session::SessionService;
use auth::services::sign_in::{
    BeginAttempt, Outcome, ReportFactor, SignInError, SignInService, StartSignIn,
};
use auth::utils::method::SignInMethod;
use base::entities::redis::RedisDb;
use base::services::config::{ConfigLoader, ConfigUpdater, UpdateConfig};
use kanau::processor::Processor;
use membership::services::query::MembershipQueryService;
use membership::services::resolver::PermissionResolver;
use sqlx::PgPool;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use uuid::Uuid;
use wakuwaku::deps::iggy::prelude::{Client, IggyClient};
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::iggy::Publisher;

async fn services(pool: &PgPool) -> (SignInService, ConfigUpdater) {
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
    let config = ConfigLoader::new(Db::new(PgSource::new(pool.clone())), redis.clone());
    let sign_in = SignInService::new(
        redis.clone(),
        publisher.clone(),
        config.clone(),
        SessionService::new(
            Db::new(PgSource::new(pool.clone())),
            redis.clone(),
            publisher,
            config,
        ),
        MembershipQueryService::new(Db::new(PgSource::new(pool.clone()))),
        PermissionResolver::new(Db::new(PgSource::new(pool.clone())), redis.clone()),
    );
    let updater = ConfigUpdater::new(Db::new(PgSource::new(pool.clone())), redis);
    (sign_in, updater)
}

/// How many failed attempts on a fresh identifier are let through before
/// one is refused as locked, trying up to `tries`.
async fn failures_until_locked(sign_in: &SignInService, tries: u32) -> Option<u32> {
    let [a, b, c, ..] = Uuid::new_v4().into_bytes();
    let ip = IpAddr::V4(Ipv4Addr::new(10, a, b, c));
    let flow = sign_in
        .process(StartSignIn {
            identifier: Some(format!("u{}", Uuid::new_v4().simple())),
            return_to: None,
            ip,
        })
        .await
        .unwrap()
        .flow;
    for failed in 0..tries {
        let attempt = sign_in
            .process(BeginAttempt {
                flow: flow.clone(),
                method: SignInMethod::Password,
                ip,
                user_agent: None,
            })
            .await;
        match attempt {
            Ok(attempt) => {
                sign_in
                    .process(ReportFactor {
                        attempt,
                        outcome: Outcome::Failed,
                    })
                    .await
                    .unwrap();
            }
            Err(SignInError::Locked { .. }) => return Some(failed),
            Err(other) => panic!("unexpected refusal: {other:?}"),
        }
    }
    None
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_setting_decides_how_many_failures_lock_and_whether_any_does(pool: PgPool) {
    let (sign_in, updater) = services(&pool).await;
    let set = async |value: FailToBanConfig| {
        updater
            .process(UpdateConfig { value, by: None })
            .await
            .unwrap();
    };

    set(FailToBanConfig {
        max_failures: 2,
        ..FailToBanConfig::default()
    })
    .await;
    let strict = failures_until_locked(&sign_in, 10).await;

    set(FailToBanConfig {
        enabled: false,
        ..FailToBanConfig::default()
    })
    .await;
    let disabled = failures_until_locked(&sign_in, 10).await;

    set(FailToBanConfig::default()).await;
    let default = failures_until_locked(&sign_in, 10).await;

    assert_eq!(strict, Some(2));
    assert_eq!(disabled, None);
    assert_eq!(default, Some(FailToBanConfig::default().max_failures));
}
