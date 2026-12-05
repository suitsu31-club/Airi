//! The sign-in flow: a verified method signs a member in once, repeated
//! failures lock an identifier whether or not it names a member, and a
//! step-up refreshes its session.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`, with the stream `IGGY_STREAM`,
//! default `airi`, and the `auth_session` and `auth_sign_in` topics
//! provisioned).
//!
//! Redis outlives a test run and is shared by every test database, so each
//! test signs in with a username and from an address no other run used,
//! and none changes `@auth/policy` or `@auth/fail_to_ban`: the tests run
//! on their defaults.

use auth::config::FailToBanConfig;
use auth::services::session::{CreateSession, ResolveSession, ResolvedSession, SessionService};
use auth::services::sign_in::{
    BeginAttempt, CompleteSignIn, FindStep, Outcome, ReportFactor, Reported, SignInError,
    SignInService, StartSignIn, StartStepUp, Started, Step,
};
use auth::utils::method::SignInMethod;
use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use kanau::processor::Processor;
use membership::services::member::MemberId;
use membership::services::query::MembershipQueryService;
use membership::services::resolver::PermissionResolver;
use rebac::{AuthMethod, Caller, Subject};
use sqlx::PgPool;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use uuid::Uuid;
use wakuwaku::deps::iggy::prelude::{Client, IggyClient};
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::iggy::Publisher;

struct Env {
    pool: PgPool,
    sessions: SessionService,
    sign_in: SignInService,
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
    let sessions = SessionService::new(
        Db::new(PgSource::new(pool.clone())),
        redis.clone(),
        publisher.clone(),
        config.clone(),
    );
    Env {
        sign_in: SignInService::new(
            redis.clone(),
            publisher,
            config,
            sessions.clone(),
            MembershipQueryService::new(Db::new(PgSource::new(pool.clone()))),
            PermissionResolver::new(Db::new(PgSource::new(pool.clone())), redis),
        ),
        sessions,
        pool,
    }
}

/// A username no other test run used.
fn username() -> String {
    format!("u{}", Uuid::new_v4().simple())
}

/// A client address no other test run used, give or take.
fn address() -> IpAddr {
    let [a, b, c, ..] = Uuid::new_v4().into_bytes();
    IpAddr::V4(Ipv4Addr::new(10, a, b, c))
}

/// An active member named `username`.
async fn seed_member(pool: &PgPool, username: &str) -> MemberId {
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

impl Env {
    async fn start(&self, identifier: &str, ip: IpAddr) -> Started {
        self.sign_in
            .process(StartSignIn {
                identifier: Some(identifier.to_owned()),
                return_to: Some("/apps?tab=1".to_owned()),
                ip,
            })
            .await
            .unwrap()
    }

    /// Check one credential with `method` and report `outcome`.
    async fn attempt(
        &self,
        flow: &str,
        method: SignInMethod,
        ip: IpAddr,
        outcome: Outcome,
    ) -> Result<Reported, SignInError> {
        let attempt = self
            .sign_in
            .process(BeginAttempt {
                flow: flow.to_owned(),
                method,
                ip,
                user_agent: None,
            })
            .await?;
        self.sign_in
            .process(ReportFactor { attempt, outcome })
            .await
    }

    async fn complete(
        &self,
        flow: &str,
        ip: IpAddr,
    ) -> Result<auth::services::sign_in::Completed, SignInError> {
        self.sign_in
            .process(CompleteSignIn {
                flow: flow.to_owned(),
                ip,
                user_agent: Some("test".to_owned()),
            })
            .await
    }

    async fn resolve(&self, token: &str) -> Option<ResolvedSession> {
        self.sessions
            .process(ResolveSession {
                token: token.to_owned(),
            })
            .await
            .unwrap()
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_verified_method_signs_a_member_in_once(pool: PgPool) {
    let env = env(pool).await;
    let ip = address();
    let name = username();
    let member = seed_member(&env.pool, &name).await;

    let started = env.start(&name.to_uppercase(), ip).await;
    assert!(started.flow.starts_with("flw_"));
    assert!(
        matches!(&started.step, Step::Primary(methods) if methods.contains(&SignInMethod::Password))
    );

    // An identifier that names nobody begins the same flow, and its attempt
    // is let through with nobody to check.
    let unknown = env.start(&username(), ip).await;
    assert_eq!(unknown.step, started.step);
    let nobody = env
        .sign_in
        .process(BeginAttempt {
            flow: unknown.flow,
            method: SignInMethod::Password,
            ip,
            user_agent: None,
        })
        .await
        .unwrap();
    assert_eq!(nobody.member(), None);

    // Nothing is verified yet, and a code alone begins nothing.
    assert!(matches!(
        env.complete(&started.flow, ip).await,
        Err(SignInError::Incomplete)
    ));
    assert!(matches!(
        env.attempt(&started.flow, SignInMethod::Totp, ip, Outcome::Failed)
            .await,
        Err(SignInError::MethodNotOffered)
    ));

    let attempt = env
        .sign_in
        .process(BeginAttempt {
            flow: started.flow.clone(),
            method: SignInMethod::Password,
            ip,
            user_agent: None,
        })
        .await
        .unwrap();
    assert_eq!(attempt.member(), Some(member));
    let reported = env
        .sign_in
        .process(ReportFactor {
            attempt,
            outcome: Outcome::Verified(member),
        })
        .await
        .unwrap();
    assert_eq!(reported, Reported::Accepted(Step::Complete));
    let step = env
        .sign_in
        .process(FindStep {
            flow: started.flow.clone(),
        })
        .await
        .unwrap();
    assert_eq!(step, Step::Complete);

    let completed = env.complete(&started.flow, ip).await.unwrap();
    assert_eq!(completed.return_to.as_deref(), Some("/apps?tab=1"));
    let created = completed.session.unwrap();
    let session = env.resolve(&created.token).await.unwrap();
    assert_eq!(session.member, member);
    assert_eq!(session.methods, vec![AuthMethod::Password]);

    // The flow is used up.
    assert!(matches!(
        env.complete(&started.flow, ip).await,
        Err(SignInError::FlowNotFound)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_return_target_off_the_web_origin_begins_no_flow(pool: PgPool) {
    let env = env(pool).await;
    let started = env
        .sign_in
        .process(StartSignIn {
            identifier: None,
            return_to: Some("https://evil.example/".to_owned()),
            ip: address(),
        })
        .await;
    assert!(matches!(started, Err(SignInError::InvalidReturnTarget)));
}

#[sqlx::test(migrations = "../../migrations")]
async fn repeated_failures_lock_an_identifier_whether_or_not_it_names_a_member(pool: PgPool) {
    let env = env(pool).await;
    let limits = FailToBanConfig::default();
    let known = username();
    seed_member(&env.pool, &known).await;
    let bystander = username();
    let bystander_id = seed_member(&env.pool, &bystander).await;

    for identifier in [known, username()] {
        let ip = address();
        let flow = env.start(&identifier, ip).await.flow;
        for _ in 0..limits.max_failures {
            let reported = env
                .attempt(&flow, SignInMethod::Password, ip, Outcome::Failed)
                .await
                .unwrap();
            assert_eq!(reported, Reported::Rejected);
        }

        // Locked: in this flow, and in a new one from another address.
        let elsewhere = address();
        let again = env.start(&identifier, elsewhere).await.flow;
        for (flow, ip) in [(&flow, ip), (&again, elsewhere)] {
            let refused = env
                .attempt(flow, SignInMethod::Password, ip, Outcome::Failed)
                .await;
            let Err(SignInError::Locked { retry_after }) = refused else {
                panic!("expected a lockout, got {refused:?}");
            };
            assert!(retry_after > Duration::ZERO);
            assert!(retry_after <= Duration::from_secs(limits.ban_time_secs));
        }

        // Another identifier still signs in from the address that failed.
        let other = env.start(&bystander, ip).await.flow;
        let reported = env
            .attempt(
                &other,
                SignInMethod::Password,
                ip,
                Outcome::Verified(bystander_id),
            )
            .await
            .unwrap();
        assert_eq!(reported, Reported::Accepted(Step::Complete));
    }
}

#[allow(clippy::disallowed_methods)]
fn caller(member: MemberId, session: Uuid) -> Caller {
    Caller::new(
        Subject::Member(member.0),
        session,
        SystemTime::now(),
        vec![AuthMethod::Password],
    )
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_step_up_refreshes_its_session_instead_of_creating_one(pool: PgPool) {
    let env = env(pool).await;
    let ip = address();
    let member = seed_member(&env.pool, &username()).await;
    let other = seed_member(&env.pool, &username()).await;
    let created = env
        .sessions
        .process(CreateSession {
            member,
            methods: vec![AuthMethod::Password],
            ip: Some(ip),
            user_agent: None,
        })
        .await
        .unwrap();
    // Cached, as after any request.
    let before = env.resolve(&created.token).await.unwrap();
    tokio::time::sleep(Duration::from_millis(20)).await;

    let started = env
        .sign_in
        .process(StartStepUp {
            caller: caller(member, created.session.id),
            return_to: None,
            ip,
        })
        .await
        .unwrap();
    // Someone else's credential doesn't count for this member.
    let wrong = env
        .attempt(
            &started.flow,
            SignInMethod::Passkey,
            ip,
            Outcome::Verified(other),
        )
        .await
        .unwrap();
    assert_eq!(wrong, Reported::Rejected);
    let reported = env
        .attempt(
            &started.flow,
            SignInMethod::Passkey,
            ip,
            Outcome::Verified(member),
        )
        .await
        .unwrap();
    assert_eq!(reported, Reported::Accepted(Step::Complete));

    let completed = env.complete(&started.flow, ip).await.unwrap();
    assert!(completed.session.is_none());
    let after = env.resolve(&created.token).await.unwrap();
    assert_eq!(after.id, before.id);
    assert!(after.authenticated_at > before.authenticated_at);
    assert_eq!(after.methods, vec![AuthMethod::Passkey]);
}
