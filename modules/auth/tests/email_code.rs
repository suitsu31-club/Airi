//! Email codes: a mailed code or link signs its member in once, a link
//! opened in another browser needs a confirmation and takes the flow over,
//! a step-up's link stays in its browser, codes take a few tries and are
//! limited per identifier, and a code verifies a contact address.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`, with the stream `IGGY_STREAM`,
//! default `airi`, and the `auth_session`, `auth_sign_in` and
//! `auth_email_code` topics provisioned). The tests run on the default
//! `@auth/policy`, `@auth/fail_to_ban` and `@auth/email_code`: Redis is
//! shared by every test database, so none changes them.
//!
//! The codes mailed are random and leave only in the event, so a test
//! replaces the stored code with one it knows, as a request would store it.

use auth::config::EmailCodeConfig;
use auth::entities::redis::email_code::{
    CONTACT_CODES, ContactKey, PendingContactCode, PendingSignInCode, SIGN_IN_CODES, SIGN_IN_LINKS,
    SignInLink,
};
use auth::services::OwnGuard;
use auth::services::email_code::{
    CheckEmailCode, ConfirmSignInLink, EmailCodeError, EmailCodeService, LinkConfirmed, LinkOpened,
    OpenSignInLink, RequestContactVerification, RequestSignInCode, VerifyContactAddress,
};
use auth::services::session::{CreateSession, SessionService};
use auth::services::sign_in::{
    CompleteSignIn, FindStep, Reported, SignInError, SignInService, StartSignIn, StartStepUp,
    Started, Step,
};
use auth::utils::email_code;
use auth::utils::token::{self, MAGIC_LINK_PREFIX};
use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use kanau::processor::Processor;
use membership::services::access::MemberObject;
use membership::services::authz_cache::membership_db;
use membership::services::member::{ContactAddressId, MemberId, MemberService};
use membership::services::query::MembershipQueryService;
use membership::services::resolver::PermissionResolver;
use rebac::{Action, AuthMethod, Caller, Subject};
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

const CODE: &str = "246810";

struct Env {
    pool: PgPool,
    redis: RedisDb<ReadWrite>,
    resolver: PermissionResolver,
    sessions: SessionService,
    sign_in: SignInService,
    codes: EmailCodeService,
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
    Env {
        codes: EmailCodeService::new(
            redis.clone(),
            publisher,
            config,
            sign_in.clone(),
            membership,
            members,
        ),
        sign_in,
        sessions,
        resolver,
        redis,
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

/// An address of `member`, at a domain no other test run used.
async fn seed_address(
    pool: &PgPool,
    member: MemberId,
    verified: bool,
) -> (ContactAddressId, String) {
    let id = Uuid::now_v7();
    let address = format!("ann@{}.example.com", Uuid::new_v4().simple());
    sqlx::query(
        r#"INSERT INTO "membership"."contact_address" ("id", "member_id", "address", "verified")
           VALUES ($1, $2, $3, $4)"#,
    )
    .bind(id)
    .bind(member.0)
    .bind(&address)
    .bind(verified)
    .execute(pool)
    .await
    .unwrap();
    (ContactAddressId(id), address)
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

    /// Replace `flow`'s code with [`CODE`] and a link, mailed to `member`,
    /// as a request stores them. Answers the link's token.
    async fn plant(&self, flow: &str, member: Option<MemberId>, step_up: bool) -> String {
        let issue_id = Uuid::new_v4();
        let link = token::generate(MAGIC_LINK_PREFIX);
        let link_hash = token::hash(&link);
        let flow = token::hash(flow);
        self.redis
            .process(SIGN_IN_CODES.put(
                &flow,
                PendingSignInCode {
                    issue_id,
                    member_id: member.map(|member| member.0),
                    code_hash: Some(email_code::hash(issue_id, CODE)),
                    link_hash: Some(link_hash.0),
                    step_up,
                },
            ))
            .await
            .unwrap();
        self.redis
            .process(SIGN_IN_LINKS.put(&link_hash, SignInLink { flow_hash: flow.0 }))
            .await
            .unwrap();
        link
    }

    async fn stored(&self, flow: &str) -> Option<PendingSignInCode> {
        self.redis
            .process(SIGN_IN_CODES.get(&token::hash(flow)))
            .await
            .unwrap()
    }

    async fn check(&self, flow: &str, code: &str, ip: IpAddr) -> Reported {
        self.codes
            .process(CheckEmailCode {
                flow: flow.to_owned(),
                code: code.to_owned(),
                ip,
                user_agent: None,
            })
            .await
            .unwrap()
    }

    async fn open(&self, link: &str, flow: Option<&str>, ip: IpAddr) -> LinkOpened {
        self.codes
            .process(OpenSignInLink {
                link: link.to_owned(),
                flow: flow.map(str::to_owned),
                ip,
                user_agent: None,
            })
            .await
            .unwrap()
    }

    async fn own(&self, member: MemberId) -> OwnGuard {
        prove(
            Action::new(caller(member, Uuid::now_v7()), MemberObject(member)),
            &self.resolver,
            CheckOrder::Sequential,
        )
        .await
        .unwrap()
    }

    async fn verified(&self, address: ContactAddressId) -> bool {
        sqlx::query_scalar(
            r#"SELECT "verified" FROM "membership"."contact_address" WHERE "id" = $1"#,
        )
        .bind(address.0)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn asking_answers_the_same_whether_or_not_the_identifier_names_a_member(pool: PgPool) {
    let env = env(pool).await;
    let ip = address();
    let name = username();
    let member = seed_member(&env.pool, &name).await;

    for (identifier, expected) in [(name, Some(member.0)), (username(), None)] {
        let flow = env.start(&identifier, ip).await;
        env.codes
            .process(RequestSignInCode {
                flow: flow.clone(),
                ip,
            })
            .await
            .unwrap();
        let stored = env.stored(&flow).await.unwrap();
        assert_eq!(stored.member_id, expected);
        assert!(stored.code_hash.is_some() && stored.link_hash.is_some());
        assert!(!stored.step_up);
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_flow_without_an_identifier_has_nobody_to_mail(pool: PgPool) {
    let env = env(pool).await;
    let ip = address();
    let Started { flow, .. } = env
        .sign_in
        .process(StartSignIn {
            identifier: None,
            return_to: None,
            ip,
        })
        .await
        .unwrap();
    let refused = env.codes.process(RequestSignInCode { flow, ip }).await;
    assert!(matches!(
        refused,
        Err(EmailCodeError::SignIn(SignInError::Internal(
            base::Error::InvalidInput
        )))
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_identifier_is_sent_a_limited_number_of_codes(pool: PgPool) {
    let env = env(pool).await;
    let name = username();
    let flow = env.start(&name, address()).await;
    let limit = EmailCodeConfig::default().max_requests;
    for _ in 0..limit {
        // A new client address each time: the identifier's limit is hit.
        env.codes
            .process(RequestSignInCode {
                flow: flow.clone(),
                ip: address(),
            })
            .await
            .unwrap();
    }
    let refused = env
        .codes
        .process(RequestSignInCode {
            flow,
            ip: address(),
        })
        .await;
    assert!(
        matches!(
            refused,
            Err(EmailCodeError::RateLimited {
                retry_after: Some(_)
            })
        ),
        "{refused:?}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_code_signs_its_member_in_once(pool: PgPool) {
    let env = env(pool).await;
    let ip = address();
    let name = username();
    let member = seed_member(&env.pool, &name).await;
    let flow = env.start(&name, ip).await;
    env.plant(&flow, Some(member), false).await;

    assert_eq!(env.check(&flow, "135791", ip).await, Reported::Rejected);
    assert_eq!(
        env.check(&flow, "246 810", ip).await,
        Reported::Accepted(Step::Complete)
    );
    // The code and its link are used up.
    assert_eq!(env.stored(&flow).await, None);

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
    assert_eq!(session.methods, vec![AuthMethod::EmailCode]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_code_takes_a_few_tries_then_is_used_up(pool: PgPool) {
    let env = env(pool).await;
    let ip = address();
    let name = username();
    let member = seed_member(&env.pool, &name).await;
    let flow = env.start(&name, ip).await;
    env.plant(&flow, Some(member), false).await;

    for _ in 0..EmailCodeConfig::default().max_attempts {
        assert_eq!(env.check(&flow, "135791", ip).await, Reported::Rejected);
    }
    // The right code, one try too late.
    assert_eq!(env.check(&flow, CODE, ip).await, Reported::Rejected);
    assert_eq!(env.stored(&flow).await, None);
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_identifier_naming_nobody_is_never_signed_in(pool: PgPool) {
    let env = env(pool).await;
    let ip = address();
    let flow = env.start(&username(), ip).await;
    // Even the right code or link: none was mailed.
    env.plant(&flow, None, false).await;
    assert_eq!(env.check(&flow, CODE, ip).await, Reported::Rejected);
    let link = env.plant(&flow, None, false).await;
    assert_eq!(
        env.open(&link, Some(&flow), ip).await,
        LinkOpened::Reported(Reported::Rejected)
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_link_opened_in_the_flows_browser_signs_in(pool: PgPool) {
    let env = env(pool).await;
    let ip = address();
    let name = username();
    let member = seed_member(&env.pool, &name).await;
    let flow = env.start(&name, ip).await;
    let link = env.plant(&flow, Some(member), false).await;

    assert_eq!(
        env.open(&link, Some(&flow), ip).await,
        LinkOpened::Reported(Reported::Accepted(Step::Complete))
    );
    // The link and its code are used up.
    let again = env
        .codes
        .process(OpenSignInLink {
            link,
            flow: Some(flow.clone()),
            ip,
            user_agent: None,
        })
        .await;
    assert!(matches!(again, Err(EmailCodeError::LinkNotFound)));
    assert_eq!(env.stored(&flow).await, None);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_link_opened_elsewhere_asks_first_then_takes_the_flow_over(pool: PgPool) {
    let env = env(pool).await;
    let ip = address();
    let name = username();
    let member = seed_member(&env.pool, &name).await;
    let flow = env.start(&name, ip).await;
    let link = env.plant(&flow, Some(member), false).await;

    // Another browser, or a mail scanner: nothing is used.
    for held in [None, Some(env.start(&name, ip).await)] {
        assert_eq!(
            env.open(&link, held.as_deref(), ip).await,
            LinkOpened::ConfirmationRequired {
                username: Some(name.clone())
            }
        );
    }
    assert!(env.stored(&flow).await.is_some());

    let LinkConfirmed {
        flow: moved,
        reported,
    } = env
        .codes
        .process(ConfirmSignInLink {
            link: link.clone(),
            ip,
            user_agent: None,
        })
        .await
        .unwrap();
    assert_eq!(reported, Reported::Accepted(Step::Complete));
    // The first browser's flow is gone.
    let gone = env.sign_in.process(FindStep { flow }).await;
    assert!(matches!(gone, Err(SignInError::FlowNotFound)));
    let again = env
        .codes
        .process(ConfirmSignInLink {
            link,
            ip,
            user_agent: None,
        })
        .await;
    assert!(matches!(again, Err(EmailCodeError::LinkNotFound)));

    let completed = env
        .sign_in
        .process(CompleteSignIn {
            flow: moved,
            ip,
            user_agent: None,
        })
        .await
        .unwrap();
    assert_eq!(completed.session.unwrap().session.member, member);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_newer_code_replaces_the_older_link(pool: PgPool) {
    let env = env(pool).await;
    let ip = address();
    let name = username();
    let member = seed_member(&env.pool, &name).await;
    let flow = env.start(&name, ip).await;
    let old = env.plant(&flow, Some(member), false).await;
    env.plant(&flow, Some(member), false).await;
    let opened = env
        .codes
        .process(OpenSignInLink {
            link: old,
            flow: Some(flow),
            ip,
            user_agent: None,
        })
        .await;
    assert!(matches!(opened, Err(EmailCodeError::LinkNotFound)));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_step_ups_link_works_only_in_its_browser(pool: PgPool) {
    let env = env(pool).await;
    let ip = address();
    let member = seed_member(&env.pool, &username()).await;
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
    let Started { flow, .. } = env
        .sign_in
        .process(StartStepUp {
            caller: caller(member, created.session.id),
            return_to: None,
            ip,
        })
        .await
        .unwrap();
    env.codes
        .process(RequestSignInCode {
            flow: flow.clone(),
            ip,
        })
        .await
        .unwrap();
    let stored = env.stored(&flow).await.unwrap();
    assert_eq!(stored.member_id, Some(member.0));
    assert!(stored.step_up);

    let link = env.plant(&flow, Some(member), true).await;
    assert_eq!(env.open(&link, None, ip).await, LinkOpened::WrongBrowser);
    let refused = env
        .codes
        .process(ConfirmSignInLink {
            link: link.clone(),
            ip,
            user_agent: None,
        })
        .await;
    assert!(matches!(
        refused,
        Err(EmailCodeError::SignIn(SignInError::StepUpElsewhere))
    ));
    assert_eq!(
        env.open(&link, Some(&flow), ip).await,
        LinkOpened::Reported(Reported::Accepted(Step::Complete))
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_code_verifies_a_contact_address(pool: PgPool) {
    let env = env(pool).await;
    let member = seed_member(&env.pool, &username()).await;
    let other = seed_member(&env.pool, &username()).await;
    let (id, _) = seed_address(&env.pool, member, false).await;
    let (verified, _) = seed_address(&env.pool, member, true).await;

    env.codes
        .process(RequestContactVerification {
            guard: env.own(member).await,
            address: id,
        })
        .await
        .unwrap();
    // Not another member's address, nor a verified one.
    let theirs = env
        .codes
        .process(RequestContactVerification {
            guard: env.own(other).await,
            address: id,
        })
        .await;
    assert!(matches!(
        theirs,
        Err(EmailCodeError::Internal(base::Error::NotFound))
    ));
    let done = env
        .codes
        .process(RequestContactVerification {
            guard: env.own(member).await,
            address: verified,
        })
        .await;
    assert!(matches!(
        done,
        Err(EmailCodeError::Internal(base::Error::InvalidInput))
    ));

    // The code mailed is random: replace it with one we know.
    let issue_id = Uuid::new_v4();
    env.redis
        .process(CONTACT_CODES.put(
            &ContactKey(id.0),
            PendingContactCode {
                issue_id,
                member_id: member.0,
                code_hash: email_code::hash(issue_id, CODE),
                link_hash: token::hash(&token::generate(MAGIC_LINK_PREFIX)).0,
            },
        ))
        .await
        .unwrap();
    let verify = |guard, code: &str| VerifyContactAddress {
        guard,
        address: id,
        code: code.to_owned(),
    };
    for (guard, code) in [
        (env.own(member).await, "135791"),
        (env.own(other).await, CODE),
    ] {
        let wrong = env.codes.process(verify(guard, code)).await;
        assert!(matches!(wrong, Err(EmailCodeError::WrongCode)), "{wrong:?}");
    }
    assert!(!env.verified(id).await);
    env.codes
        .process(verify(env.own(member).await, CODE))
        .await
        .unwrap();
    assert!(env.verified(id).await);
    // Used up.
    let again = env.codes.process(verify(env.own(member).await, CODE)).await;
    assert!(matches!(again, Err(EmailCodeError::WrongCode)));
}
