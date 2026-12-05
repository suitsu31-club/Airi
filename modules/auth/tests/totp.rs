//! TOTP and recovery codes: an authenticator is enrolled only with its
//! current code, a code's step works once, and recovery codes work once
//! and are replaced when regenerated.
//!
//! The sign-in flow offers neither before a second factor is required,
//! which only `@auth/policy` asks for, and Redis is shared by every test
//! database, so no test changes it: the tests check what the flow's checks
//! rest on, the use of a step and of a code.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`, with the stream `IGGY_STREAM`,
//! default `airi`, and the `auth_session` and `auth_sign_in` topics
//! provisioned).

use auth::entities::db::recovery_code::UseRecoveryCode;
use auth::entities::db::totp::{FindTotp, RecordTotpUse};
use auth::services::session::SessionService;
use auth::services::sign_in::SignInService;
use auth::services::totp::{
    ConfirmTotpEnrolment, FindSecondFactors, RegenerateRecoveryCodes, RemoveTotp,
    StartTotpEnrolment, TotpEnrolment, TotpError, TotpService,
};
use auth::services::{OwnGuard, SteppedUpGuard};
use auth::utils::recovery_code;
use base::Error;
use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use kanau::processor::Processor;
use membership::services::access::MemberObject;
use membership::services::member::MemberId;
use membership::services::query::MembershipQueryService;
use membership::services::resolver::PermissionResolver;
use rebac::{Action, AuthMethod, Caller, Subject};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::SystemTime;
use totp_rs::{Builder, Secret};
use uuid::Uuid;
use wakuwaku::deps::iggy::prelude::{Client, IggyClient};
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::{CheckOrder, prove};

struct Env {
    db: Db<PgSource, ReadWrite>,
    pool: PgPool,
    resolver: PermissionResolver,
    totp: TotpService,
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
    let config = ConfigLoader::new(Db::new(PgSource::new(pool.clone())), redis.clone());
    let membership = MembershipQueryService::new(Db::new(PgSource::new(pool.clone())));
    let resolver = PermissionResolver::new(Db::new(PgSource::new(pool.clone())), redis.clone());
    let sessions = SessionService::new(
        Db::new(PgSource::new(pool.clone())),
        redis.clone(),
        publisher.clone(),
        config.clone(),
    );
    let sign_in = SignInService::new(
        redis.clone(),
        publisher.clone(),
        config.clone(),
        sessions,
        membership.clone(),
        resolver.clone(),
    );
    Env {
        totp: TotpService::new(
            Db::new(PgSource::new(pool.clone())),
            redis,
            config,
            sign_in,
            membership,
            publisher,
        ),
        db: Db::new(PgSource::new(pool.clone())),
        resolver,
        pool,
    }
}

/// An active member with a username no other test run used.
async fn seed_member(pool: &PgPool) -> MemberId {
    let id = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO "membership"."subject" ("id", "kind") VALUES ($1, 'member')"#)
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."member" ("id", "state", "username", "display_name")
           VALUES ($1, 'active', $2, 'Ann')"#,
    )
    .bind(id)
    .bind(format!("u{}", Uuid::new_v4().simple()))
    .execute(pool)
    .await
    .unwrap();
    MemberId(id)
}

/// `member`, signed in just now in a session of its own.
#[allow(clippy::disallowed_methods)]
fn caller(member: MemberId) -> Caller {
    Caller::new(
        Subject::Member(member.0),
        Uuid::now_v7(),
        SystemTime::now(),
        vec![AuthMethod::Passkey],
    )
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// The code an app holding the base32 `secret` shows at `unix_secs`.
fn code(secret: &str, unix_secs: u64) -> String {
    Builder::new()
        .with_secret(Secret::try_from_base32(secret).unwrap())
        .build()
        .unwrap()
        .generate(unix_secs)
        .to_string()
}

impl Env {
    async fn stepped_up(&self, caller: &Caller) -> SteppedUpGuard {
        let Subject::Member(member) = caller.subject() else {
            unreachable!()
        };
        prove(
            Action::new(caller.clone(), MemberObject(MemberId(member))),
            &self.resolver,
            CheckOrder::Sequential,
        )
        .await
        .unwrap()
    }

    async fn own(&self, caller: &Caller) -> OwnGuard {
        let Subject::Member(member) = caller.subject() else {
            unreachable!()
        };
        prove(
            Action::new(caller.clone(), MemberObject(MemberId(member))),
            &self.resolver,
            CheckOrder::Sequential,
        )
        .await
        .unwrap()
    }

    async fn start(&self, caller: &Caller) -> TotpEnrolment {
        self.totp
            .process(StartTotpEnrolment {
                guard: self.stepped_up(caller).await,
            })
            .await
            .unwrap()
    }

    async fn confirm(&self, caller: &Caller, code: String) -> Result<Vec<String>, TotpError> {
        self.totp
            .process(ConfirmTotpEnrolment {
                guard: self.stepped_up(caller).await,
                code,
            })
            .await
    }

    /// Use up `member`'s recovery `code`, as the sign-in flow does.
    async fn use_code(&self, member: MemberId, code: &str) -> bool {
        let normalized = recovery_code::normalize(code).unwrap();
        self.db
            .process(UseRecoveryCode {
                member_id: member,
                code_hash: recovery_code::hash(member.0, &normalized).to_vec(),
            })
            .await
            .unwrap()
    }

    async fn record(&self, member: MemberId, step: i64) -> bool {
        let row = self
            .db
            .process(FindTotp { member_id: member })
            .await
            .unwrap()
            .unwrap();
        self.db
            .process(RecordTotpUse {
                member_id: member,
                secret: row.secret,
                step,
                at: row.created_at,
            })
            .await
            .unwrap()
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_authenticator_is_enrolled_with_its_current_code_only(pool: PgPool) {
    let env = env(pool).await;
    let member = seed_member(&env.pool).await;
    let caller = caller(member);

    let enrolment = env.start(&caller).await;
    assert!(enrolment.uri.starts_with("otpauth://totp/"));
    assert!(enrolment.uri.contains(&enrolment.secret));
    // A code of another time is wrong, and the enrolment still waits.
    let stale = code(&enrolment.secret, now_secs() - 120);
    assert!(matches!(
        env.confirm(&caller, stale).await,
        Err(TotpError::WrongCode)
    ));
    // Another session has no enrolment.
    let elsewhere = self::caller(member);
    let current = code(&enrolment.secret, now_secs());
    assert!(matches!(
        env.confirm(&elsewhere, current.clone()).await,
        Err(TotpError::NoEnrolment)
    ));

    let codes = env.confirm(&caller, current.clone()).await.unwrap();
    assert_eq!(codes.len(), recovery_code::COUNT);
    // The enrolment is used up.
    assert!(matches!(
        env.confirm(&caller, current).await,
        Err(TotpError::NoEnrolment)
    ));
    let factors = env
        .totp
        .process(FindSecondFactors {
            guard: env.own(&caller).await,
        })
        .await
        .unwrap();
    assert!(factors.totp_enrolled_at.is_some());
    assert_eq!(factors.totp_last_used_at, None);
    assert_eq!(factors.recovery_codes_left, 10);

    // Enrolling again replaces the authenticator and the codes.
    let again = env.start(&caller).await;
    assert_ne!(again.secret, enrolment.secret);
    let new_codes = env
        .confirm(&caller, code(&again.secret, now_secs()))
        .await
        .unwrap();
    assert!(!env.use_code(member, &codes[0]).await);
    assert!(env.use_code(member, &new_codes[0]).await);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_step_is_used_once_the_confirmation_included(pool: PgPool) {
    let env = env(pool).await;
    let member = seed_member(&env.pool).await;
    let caller = caller(member);
    let enrolment = env.start(&caller).await;
    env.confirm(&caller, code(&enrolment.secret, now_secs()))
        .await
        .unwrap();
    let confirmed = env
        .db
        .process(FindTotp { member_id: member })
        .await
        .unwrap()
        .unwrap()
        .last_used_step;
    // The confirmation used the current step, or the one before.
    let now = i64::try_from(now_secs() / 30).unwrap();
    assert!((now - 1..=now).contains(&confirmed), "{confirmed} {now}");

    assert!(!env.record(member, confirmed).await);
    assert!(!env.record(member, confirmed - 1).await);
    assert!(env.record(member, confirmed + 1).await);
    assert!(!env.record(member, confirmed + 1).await);
}

#[sqlx::test(migrations = "../../migrations")]
async fn recovery_codes_work_once_until_regenerated(pool: PgPool) {
    let env = env(pool).await;
    let member = seed_member(&env.pool).await;
    let other = seed_member(&env.pool).await;
    let caller = caller(member);
    let regenerate = || async {
        env.totp
            .process(RegenerateRecoveryCodes {
                guard: env.stepped_up(&caller).await,
            })
            .await
            .unwrap()
    };

    let codes = regenerate().await;
    assert_eq!(codes.len(), recovery_code::COUNT);
    // A code is its member's only, works typed any way, and only once.
    assert!(!env.use_code(other, &codes[0]).await);
    assert!(env.use_code(member, &codes[0].to_uppercase()).await);
    assert!(!env.use_code(member, &codes[0]).await);
    let left = env
        .totp
        .process(FindSecondFactors {
            guard: env.own(&caller).await,
        })
        .await
        .unwrap()
        .recovery_codes_left;
    assert_eq!(left, 9);

    let new_codes = regenerate().await;
    assert!(!env.use_code(member, &codes[1]).await);
    assert!(env.use_code(member, &new_codes[1]).await);
}

#[sqlx::test(migrations = "../../migrations")]
async fn removing_the_authenticator_keeps_the_recovery_codes(pool: PgPool) {
    let env = env(pool).await;
    let member = seed_member(&env.pool).await;
    let caller = caller(member);
    let remove = || async {
        env.totp
            .process(RemoveTotp {
                guard: env.stepped_up(&caller).await,
            })
            .await
    };
    assert!(matches!(
        remove().await,
        Err(TotpError::Internal(Error::NotFound))
    ));
    let enrolment = env.start(&caller).await;
    let codes = env
        .confirm(&caller, code(&enrolment.secret, now_secs()))
        .await
        .unwrap();
    remove().await.unwrap();
    let factors = env
        .totp
        .process(FindSecondFactors {
            guard: env.own(&caller).await,
        })
        .await
        .unwrap();
    assert_eq!(factors.totp_enrolled_at, None);
    assert!(env.use_code(member, &codes[0]).await);
}
