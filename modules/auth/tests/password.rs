//! Passwords: a password set in a stepped-up session signs its member in
//! and ends the member's other sessions, a hash follows the configured
//! parameters, a password lets a member remove its last passkey, and an
//! invited member enrols its first password, also through an enrolment
//! link an administrator, or the operator for the first administrator,
//! issued.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`, with the stream `IGGY_STREAM`,
//! default `airi`, and the `auth_session`, `auth_sign_in`,
//! `auth_credential`, `membership_member` and `membership_grant` topics
//! provisioned). The tests run on the default `@auth/policy`,
//! `@auth/fail_to_ban` and `@auth/password`: Redis is shared by every test
//! database, so none changes them.

use argon2::Params;
use auth::config::PasswordConfig;
use auth::services::enrolment::EnrolmentService;
use auth::services::passkey::{PasskeyError, PasskeyService, RemovePasskey};
use auth::services::password::{
    CheckPassword, EnrolPassword, FindPasswordChange, PasswordError, PasswordService,
    SetMemberPassword,
};
use auth::services::session::{CreateSession, ResolveSession, SessionService};
use auth::services::sign_in::{
    CompleteSignIn, IssueAdministratorEnrolmentLink, IssueEnrolmentLink, NameEnrolment, Reported,
    SignInError, SignInService, StartEnrolment, StartEnrolmentFromLink, StartSignIn, Started, Step,
};
use auth::services::{OwnGuard, SteppedUpGuard};
use auth::utils::password::{self, RuleError};
use base::Error;
use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use kanau::processor::Processor;
use membership::services::access::{Allowed, MemberObject};
use membership::services::authz_cache::membership_db;
use membership::services::bootstrap::{BootstrapService, CreateAdministrator};
use membership::services::member::{MemberId, MemberService};
use membership::services::query::MembershipQueryService;
use membership::services::resolver::PermissionResolver;
use membership::utils::text::{VALID_DISPLAY_NAME, VALID_USERNAME};
use rebac::{Access, Action, AuthMethod, Caller, Scope, Subject};
use sqlx::PgPool;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::SystemTime;
use uuid::Uuid;
use wakuwaku::deps::iggy::prelude::{Client, IggyClient};
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::{CheckOrder, prove};

const PASSWORD: &str = "correct horse battery";
const ROOT_ROLE: &str = "00000000-0000-7000-8000-000000000001";
const IDENTITY_ADMIN_ROLE: &str = "00000000-0000-7000-8000-000000000002";
const GROUP_MAINTAINER_ROLE: &str = "00000000-0000-7000-8000-000000000003";

struct Env {
    pool: PgPool,
    resolver: PermissionResolver,
    sessions: SessionService,
    sign_in: SignInService,
    passwords: PasswordService,
    passkeys: PasskeyService,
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
        sessions.clone(),
        membership.clone(),
        resolver.clone(),
    );
    let members = MemberService::new(
        membership_db(Db::new(PgSource::new(pool.clone())), redis.clone()),
        publisher.clone(),
        config.clone(),
    );
    let bootstrap = BootstrapService::new(
        membership_db(Db::new(PgSource::new(pool.clone())), redis.clone()),
        publisher.clone(),
        config.clone(),
    );
    let enrolments = EnrolmentService::new(membership.clone(), members);
    Env {
        passwords: PasswordService::new(
            Db::new(PgSource::new(pool.clone())),
            config.clone(),
            publisher.clone(),
            sessions.clone(),
            sign_in.clone(),
            enrolments.clone(),
        ),
        passkeys: PasskeyService::new(
            Db::new(PgSource::new(pool.clone())),
            redis,
            config,
            sign_in.clone(),
            membership,
            enrolments,
            publisher,
        ),
        sign_in,
        bootstrap,
        sessions,
        resolver,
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

/// An invited member, with no names yet.
async fn seed_invited(pool: &PgPool) -> MemberId {
    let id = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO "membership"."subject" ("id", "kind") VALUES ($1, 'member')"#)
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(r#"INSERT INTO "membership"."member" ("id", "state") VALUES ($1, 'invited')"#)
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    MemberId(id)
}

/// A username a visitor could pick, no other test run used.
fn picked_username() -> String {
    format!("u{}", &Uuid::new_v4().simple().to_string()[..12])
}

/// `member`, signed in just now in `session`.
#[allow(clippy::disallowed_methods)]
fn caller(member: MemberId, session: Uuid) -> Caller {
    Caller::new(
        Subject::Member(member.0),
        session,
        SystemTime::now(),
        vec![AuthMethod::Passkey],
    )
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

    async fn set(&self, caller: &Caller, password: &str) -> Result<u64, PasswordError> {
        self.passwords
            .process(SetMemberPassword {
                guard: self.stepped_up(caller).await,
                password: password.to_owned(),
            })
            .await
    }

    async fn start(&self, identifier: &str, ip: IpAddr) -> String {
        let Started { flow, .. } = self
            .sign_in
            .process(StartSignIn {
                identifier: Some(identifier.to_owned()),
                return_to: None,
                ip,
            })
            .await
            .unwrap();
        flow
    }

    async fn check(&self, flow: &str, password: &str, ip: IpAddr) -> Reported {
        self.passwords
            .process(CheckPassword {
                flow: flow.to_owned(),
                password: password.to_owned(),
                ip,
                user_agent: None,
            })
            .await
            .unwrap()
    }

    async fn stored_hash(&self, member: MemberId) -> String {
        sqlx::query_scalar(r#"SELECT "hash" FROM "auth"."password" WHERE "member_id" = $1"#)
            .bind(member.0)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    /// Begin enrolling `member`: the flow.
    async fn start_enrolment(&self, member: MemberId, ip: IpAddr) -> String {
        self.sign_in
            .process(StartEnrolment {
                member,
                return_to: None,
                ip,
            })
            .await
            .unwrap()
            .flow
    }

    async fn name_enrolment(&self, flow: &str, username: &str) {
        self.sign_in
            .process(NameEnrolment {
                flow: flow.to_owned(),
                username: Some(VALID_USERNAME.prove(username.to_owned()).unwrap()),
                display_name: None,
            })
            .await
            .unwrap();
    }

    async fn enrol(&self, flow: &str, ip: IpAddr) -> Result<Reported, PasswordError> {
        self.passwords
            .process(EnrolPassword {
                flow: flow.to_owned(),
                password: PASSWORD.to_owned(),
                ip,
                user_agent: None,
            })
            .await
    }

    async fn member_state(&self, member: MemberId) -> String {
        sqlx::query_scalar(r#"SELECT "state"::text FROM "membership"."member" WHERE "id" = $1"#)
            .bind(member.0)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_password_signs_its_member_in(pool: PgPool) {
    let env = env(pool).await;
    let ip = address();
    let name = username();
    let member = seed_member(&env.pool, &name).await;
    let caller = caller(member, Uuid::now_v7());

    assert_eq!(
        env.passwords
            .process(FindPasswordChange {
                guard: env.own(&caller).await
            })
            .await
            .unwrap(),
        None
    );
    let min = PasswordConfig::default().min_length;
    let short = "x".repeat(usize::try_from(min).unwrap() - 1);
    assert!(matches!(
        env.set(&caller, &short).await,
        Err(PasswordError::Rule(RuleError::TooShort(_)))
    ));
    assert_eq!(env.set(&caller, PASSWORD).await.unwrap(), 0);
    assert!(
        env.passwords
            .process(FindPasswordChange {
                guard: env.own(&caller).await
            })
            .await
            .unwrap()
            .is_some()
    );

    let flow = env.start(&name, ip).await;
    assert_eq!(
        env.check(&flow, "wrong horse battery", ip).await,
        Reported::Rejected
    );
    assert_eq!(
        env.check(&flow, PASSWORD, ip).await,
        Reported::Accepted(Step::Complete)
    );
    let completed = env
        .sign_in
        .process(CompleteSignIn {
            flow,
            ip,
            user_agent: None,
        })
        .await
        .unwrap();
    let session = completed.session.unwrap().session;
    assert_eq!(session.member, member);
    assert_eq!(session.methods, vec![AuthMethod::Password]);

    // Setting a new password replaces the old one.
    env.set(&caller, "another correct horse").await.unwrap();
    let flow = env.start(&name, ip).await;
    assert_eq!(env.check(&flow, PASSWORD, ip).await, Reported::Rejected);
    assert_eq!(
        env.check(&flow, "another correct horse", ip).await,
        Reported::Accepted(Step::Complete)
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_password_checks_nobody_for_an_unknown_identifier(pool: PgPool) {
    let env = env(pool).await;
    let ip = address();
    let name = username();
    // A member without a password, and an identifier naming nobody.
    seed_member(&env.pool, &name).await;
    for identifier in [name, username()] {
        let flow = env.start(&identifier, ip).await;
        assert_eq!(env.check(&flow, PASSWORD, ip).await, Reported::Rejected);
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_invited_member_enrols_a_password_and_signs_in_with_it(pool: PgPool) {
    let env = env(pool).await;
    let ip = address();
    let invited = seed_invited(&env.pool).await;
    let name = picked_username();

    let flow = env.start_enrolment(invited, ip).await;
    env.name_enrolment(&flow, &name).await;
    assert_eq!(
        env.enrol(&flow, ip).await.unwrap(),
        Reported::Accepted(Step::Complete)
    );
    let completed = env
        .sign_in
        .process(CompleteSignIn {
            flow,
            ip,
            user_agent: None,
        })
        .await
        .unwrap();
    assert_eq!(completed.session.unwrap().session.member, invited);
    assert_eq!(env.member_state(invited).await, "active");

    let flow = env.start(&name, ip).await;
    assert_eq!(
        env.check(&flow, PASSWORD, ip).await,
        Reported::Accepted(Step::Complete)
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_password_enrolment_with_a_taken_username_leaves_the_member_invited(pool: PgPool) {
    let env = env(pool).await;
    let ip = address();
    let taken = picked_username();
    seed_member(&env.pool, &taken).await;
    let invited = seed_invited(&env.pool).await;

    let flow = env.start_enrolment(invited, ip).await;
    env.name_enrolment(&flow, &taken).await;
    assert!(matches!(
        env.enrol(&flow, ip).await,
        Err(PasswordError::NotActivated)
    ));
    let passwords: i64 =
        sqlx::query_scalar(r#"SELECT count(*) FROM "auth"."password" WHERE "member_id" = $1"#)
            .bind(invited.0)
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(passwords, 0);
    assert_eq!(env.member_state(invited).await, "invited");

    // The same flow goes on under another username.
    env.name_enrolment(&flow, &picked_username()).await;
    assert_eq!(
        env.enrol(&flow, ip).await.unwrap(),
        Reported::Accepted(Step::Complete)
    );
    assert_eq!(env.member_state(invited).await, "active");
}

#[sqlx::test(migrations = "../../migrations")]
async fn setting_a_password_ends_every_other_session(pool: PgPool) {
    let env = env(pool).await;
    let member = seed_member(&env.pool, &username()).await;
    let create = || async {
        env.sessions
            .process(CreateSession {
                member,
                methods: vec![AuthMethod::Passkey],
                ip: None,
                user_agent: None,
            })
            .await
            .unwrap()
    };
    let (current, other) = (create().await, create().await);
    let resolve = |token: String| async { env.sessions.process(ResolveSession { token }).await };

    let ended = env
        .set(&caller(member, current.session.id), PASSWORD)
        .await
        .unwrap();
    assert_eq!(ended, 1);
    assert!(resolve(current.token).await.unwrap().is_some());
    assert!(resolve(other.token).await.unwrap().is_none());
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_hash_made_under_other_parameters_is_rewritten_at_sign_in(pool: PgPool) {
    let env = env(pool).await;
    let ip = address();
    let name = username();
    let member = seed_member(&env.pool, &name).await;
    let weak = password::hash(PASSWORD, Params::new(64, 1, 1, None).unwrap()).unwrap();
    sqlx::query(r#"INSERT INTO "auth"."password" ("member_id", "hash") VALUES ($1, $2)"#)
        .bind(member.0)
        .bind(&weak)
        .execute(&env.pool)
        .await
        .unwrap();

    // A failed check leaves it as it is.
    let flow = env.start(&name, ip).await;
    assert_eq!(
        env.check(&flow, "wrong horse battery", ip).await,
        Reported::Rejected
    );
    assert_eq!(env.stored_hash(member).await, weak);

    assert_eq!(
        env.check(&flow, PASSWORD, ip).await,
        Reported::Accepted(Step::Complete)
    );
    let rewritten = env.stored_hash(member).await;
    let current = password::params(&PasswordConfig::default()).unwrap();
    assert!(!password::needs_rehash(&rewritten, &current), "{rewritten}");
    assert!(password::verify(PASSWORD, &rewritten).unwrap());
}

/// A passkey row for `member`. Removal reads only its ID, so the
/// credential is a placeholder.
async fn seed_passkey(pool: &PgPool, member: MemberId) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO "auth"."passkey" ("id", "member_id", "credential_id", "credential",
                "name", "sign_count", "backup_eligible", "backup_state")
           VALUES ($1, $2, $3, '{}', 'key', 0, false, false)"#,
    )
    .bind(id)
    .bind(member.0)
    .bind(id.as_bytes().as_slice())
    .execute(pool)
    .await
    .unwrap();
    id
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_password_lets_a_member_remove_its_last_passkey(pool: PgPool) {
    let env = env(pool).await;
    let member = seed_member(&env.pool, &username()).await;
    let caller = caller(member, Uuid::now_v7());
    let passkey = seed_passkey(&env.pool, member).await;
    let remove = || async {
        env.passkeys
            .process(RemovePasskey {
                guard: env.stepped_up(&caller).await,
                passkey,
            })
            .await
    };

    assert!(matches!(
        remove().await,
        Err(PasskeyError::LastSignInMethod)
    ));
    env.set(&caller, PASSWORD).await.unwrap();
    remove().await.unwrap();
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

/// Grant the built-in organization role `role` to the member.
async fn grant(pool: &PgPool, member: MemberId, role: &str) {
    sqlx::query(
        r#"INSERT INTO "membership"."organization_role_grant"
               ("id", "role_id", "role_kind", "subject_id", "subject_kind")
           SELECT $1, "id", "kind", $3, 'member' FROM "membership"."role" WHERE "id" = $2::uuid"#,
    )
    .bind(Uuid::now_v7())
    .bind(role)
    .bind(member.0)
    .execute(pool)
    .await
    .unwrap();
}

/// An identity administrator, with the permissions seeded.
async fn seed_admin(pool: &PgPool) -> MemberId {
    seed_permissions(pool).await;
    let admin = seed_member(pool, &username()).await;
    grant(pool, admin, IDENTITY_ADMIN_ROLE).await;
    admin
}

impl Env {
    /// `admin` issues `member` an enrolment link, guarded as the handler
    /// does: the link's token.
    async fn issue_link(&self, admin: MemberId, member: MemberId) -> Result<String, Error> {
        let guard = prove::<_, Allowed<auth::permissions::WriteEnrolmentLinks, MemberObject>>(
            Action::new(caller(admin, Uuid::now_v7()), MemberObject(member)),
            &self.resolver,
            CheckOrder::Sequential,
        )
        .await
        .map_err(Error::from)?;
        let issued = self.sign_in.process(IssueEnrolmentLink { guard }).await?;
        let token = issued.link.rsplit('/').next().unwrap().to_owned();
        assert!(token.starts_with("enl_"), "{}", issued.link);
        Ok(token)
    }

    async fn open_link(&self, link: &str, ip: IpAddr) -> Result<String, SignInError> {
        self.sign_in
            .process(StartEnrolmentFromLink {
                link: link.to_owned(),
                return_to: None,
                ip,
            })
            .await
            .map(|started| started.flow)
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_enrolment_link_enrols_its_member_once(pool: PgPool) {
    let env = env(pool).await;
    let ip = address();
    let admin = seed_admin(&env.pool).await;
    let invited = seed_invited(&env.pool).await;

    let link = env.issue_link(admin, invited).await.unwrap();
    let flow = env.open_link(&link, ip).await.unwrap();
    env.name_enrolment(&flow, &picked_username()).await;
    assert_eq!(
        env.enrol(&flow, ip).await.unwrap(),
        Reported::Accepted(Step::Complete)
    );
    assert_eq!(env.member_state(invited).await, "active");

    assert!(matches!(
        env.open_link(&link, ip).await,
        Err(SignInError::LinkNotFound)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_enrolment_link_is_only_for_an_invited_member(pool: PgPool) {
    let env = env(pool).await;
    let admin = seed_admin(&env.pool).await;
    let active = seed_member(&env.pool, &username()).await;
    assert!(matches!(
        env.issue_link(admin, active).await,
        Err(Error::InvalidInput)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_enrolment_link_never_hands_over_more_than_its_issuer_holds(pool: PgPool) {
    let env = env(pool).await;
    let admin = seed_admin(&env.pool).await;
    let invited = seed_invited(&env.pool).await;
    grant(&env.pool, invited, ROOT_ROLE).await;
    assert!(matches!(
        env.issue_link(admin, invited).await,
        Err(Error::PermissionsDenied)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_first_administrator_enrols_through_the_operators_link(pool: PgPool) {
    let env = env(pool).await;
    let ip = address();
    let name = picked_username();
    let created = env
        .bootstrap
        .process(CreateAdministrator {
            username: VALID_USERNAME.prove(name.clone()).unwrap(),
            display_name: Some(VALID_DISPLAY_NAME.prove("Admin".to_owned()).unwrap()),
            force: false,
        })
        .await
        .unwrap();
    let member = *created.member.subject();
    let issued = env
        .sign_in
        .process(IssueAdministratorEnrolmentLink {
            member: created.member,
        })
        .await
        .unwrap();
    let link = issued.link.rsplit('/').next().unwrap();

    let flow = env.open_link(link, ip).await.unwrap();
    env.name_enrolment(&flow, &name).await;
    assert_eq!(
        env.enrol(&flow, ip).await.unwrap(),
        Reported::Accepted(Step::Complete)
    );
    assert_eq!(env.member_state(member).await, "active");
    let authz = env
        .resolver
        .authz(Subject::Member(member.0), SystemTime::now())
        .await
        .unwrap();
    assert!(authz.root);
}
