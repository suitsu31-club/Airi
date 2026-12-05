//! Passkeys: a registered passkey signs its member in without an
//! identifier, each challenge is answered once, a member keeps its last
//! way to sign in, and an invited member enrols its first passkey.
//!
//! The browser and the authenticator are webauthn-authenticator-rs's
//! software passkey, made discoverable by [`DiscoverableSoftPasskey`].
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`, with the stream `IGGY_STREAM`,
//! default `airi`, and the `auth_session`, `auth_sign_in` and
//! `membership_member` topics provisioned). The tests run on the default
//! `@auth/policy` and `@base/site_metadata`.

use auth::entities::db::passkey::{ListPasskeysOfMember, RecordPasskeyUse};
use auth::services::STEP_UP_MAX_AGE_SECS;
use auth::services::enrolment::EnrolmentService;
use auth::services::passkey::{
    FinishPasskeyEnrolment, FinishPasskeySignIn, FinishRegistration, ListPasskeys, PasskeyError,
    PasskeyService, PasskeyView, RemovePasskey, StartPasskeyEnrolment, StartPasskeySignIn,
    StartRegistration,
};
use auth::services::session::SessionService;
use auth::services::sign_in::{
    CompleteSignIn, NameEnrolment, Reported, SignInError, SignInService, StartEnrolment,
    StartSignIn, Started, StartedEnrolment, Step,
};
use auth::utils::method::SignInMethod;
use auth::utils::name::VALID_CREDENTIAL_NAME;
use base::Error;
use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use kanau::processor::Processor;
use membership::services::access::MemberObject;
use membership::services::authz_cache::membership_db;
use membership::services::member::{MemberId, MemberService};
use membership::services::query::MembershipQueryService;
use membership::services::resolver::PermissionResolver;
use membership::utils::text::VALID_USERNAME;
use rebac::{Action, AuthMethod, AuthenticatedWithin, Caller, IsSelf, Subject};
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
use wakuwaku::proof::{And, CheckOrder, prove};
use webauthn_authenticator_rs::AuthenticatorBackend;
use webauthn_authenticator_rs::prelude::{
    CreationChallengeResponse, PublicKeyCredential, RegisterPublicKeyCredential,
    RequestChallengeResponse, Url, WebauthnAuthenticator, WebauthnCError,
};
use webauthn_authenticator_rs::softpasskey::SoftPasskey;
use webauthn_rs_proto::{
    AllowCredentials, PublicKeyCredentialCreationOptions, PublicKeyCredentialRequestOptions,
};

/// The default `web_origin`.
const ORIGIN: &str = "http://localhost:5173";

/// A software passkey that keeps its credentials discoverable, as a
/// platform authenticator does: it answers a request that names no
/// credential with one of its own, and returns the user handle.
/// [`SoftPasskey`] keeps every key but supports neither.
struct DiscoverableSoftPasskey {
    inner: SoftPasskey,
    /// Each credential it made, and the user handle it was made for.
    credentials: Vec<(Vec<u8>, Vec<u8>)>,
}

impl DiscoverableSoftPasskey {
    fn new() -> Self {
        Self {
            // It reports user verification, as a real passkey would after
            // asking for a PIN or a fingerprint.
            inner: SoftPasskey::new(true),
            credentials: Vec::new(),
        }
    }
}

impl AuthenticatorBackend for DiscoverableSoftPasskey {
    fn perform_register(
        &mut self,
        origin: Url,
        mut options: PublicKeyCredentialCreationOptions,
        timeout_ms: u32,
    ) -> Result<RegisterPublicKeyCredential, WebauthnCError> {
        let selection = options.authenticator_selection.as_mut().unwrap();
        assert!(selection.require_resident_key);
        selection.require_resident_key = false;
        let user = options.user.id.clone();
        let answer =
            AuthenticatorBackend::perform_register(&mut self.inner, origin, options, timeout_ms)?;
        self.credentials.push((answer.raw_id.clone(), user));
        Ok(answer)
    }

    fn perform_auth(
        &mut self,
        origin: Url,
        mut options: PublicKeyCredentialRequestOptions,
        timeout_ms: u32,
    ) -> Result<PublicKeyCredential, WebauthnCError> {
        assert!(options.allow_credentials.is_empty());
        options.allow_credentials = self
            .credentials
            .iter()
            .map(|(id, _)| AllowCredentials {
                type_: "public-key".to_owned(),
                id: id.clone(),
                transports: None,
            })
            .collect();
        let mut answer =
            AuthenticatorBackend::perform_auth(&mut self.inner, origin, options, timeout_ms)?;
        answer.response.user_handle = self
            .credentials
            .iter()
            .find(|(id, _)| *id == answer.raw_id)
            .map(|(_, user)| user.clone());
        Ok(answer)
    }
}

struct Env {
    pool: PgPool,
    resolver: PermissionResolver,
    sign_in: SignInService,
    passkeys: PasskeyService,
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
    let members = MemberService::new(
        membership_db(Db::new(PgSource::new(pool.clone())), redis.clone()),
        publisher.clone(),
        config.clone(),
    );
    Env {
        passkeys: PasskeyService::new(
            Db::new(PgSource::new(pool.clone())),
            redis,
            config,
            sign_in.clone(),
            membership.clone(),
            EnrolmentService::new(membership, members),
            publisher,
        ),
        sign_in,
        resolver,
        pool,
    }
}

/// A client address no other test run used, give or take.
fn address() -> IpAddr {
    let [a, b, c, ..] = Uuid::new_v4().into_bytes();
    IpAddr::V4(Ipv4Addr::new(10, a, b, c))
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

type Res = PermissionResolver;

/// `member`, signed in just now in a session of its own.
#[allow(clippy::disallowed_methods)]
fn caller(member: MemberId) -> Caller {
    Caller::new(
        Subject::Member(member.0),
        Uuid::now_v7(),
        SystemTime::now(),
        vec![AuthMethod::Password],
    )
}

impl Env {
    async fn stepped_up(
        &self,
        caller: &Caller,
    ) -> wakuwaku::proof::Proven<
        Action<MemberObject>,
        And<IsSelf<Res>, AuthenticatedWithin<Res, STEP_UP_MAX_AGE_SECS>>,
    > {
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

    /// Register a passkey named `name` held by `authenticator`, in the
    /// session of `caller`.
    async fn register(
        &self,
        caller: &Caller,
        authenticator: &mut DiscoverableSoftPasskey,
        name: &str,
    ) -> PasskeyView {
        let options = self
            .passkeys
            .process(StartRegistration {
                guard: self.stepped_up(caller).await,
            })
            .await
            .unwrap();
        let options: CreationChallengeResponse = serde_json::from_str(&options).unwrap();
        let answer = authenticator
            .do_registration(Url::parse(ORIGIN).unwrap(), options)
            .unwrap();
        self.passkeys
            .process(FinishRegistration {
                guard: self.stepped_up(caller).await,
                name: VALID_CREDENTIAL_NAME.prove(name.to_owned()).unwrap(),
                credential: serde_json::to_string(&answer).unwrap(),
            })
            .await
            .unwrap()
    }

    /// A challenge for `flow`, answered by `authenticator`.
    async fn answer(&self, flow: &str, authenticator: &mut DiscoverableSoftPasskey) -> String {
        let options = self
            .passkeys
            .process(StartPasskeySignIn {
                flow: flow.to_owned(),
            })
            .await
            .unwrap();
        let options: RequestChallengeResponse = serde_json::from_str(&options).unwrap();
        let answer = authenticator
            .do_authentication(Url::parse(ORIGIN).unwrap(), options)
            .unwrap();
        serde_json::to_string(&answer).unwrap()
    }

    async fn finish(
        &self,
        flow: &str,
        credential: String,
        ip: IpAddr,
    ) -> Result<Reported, PasskeyError> {
        self.passkeys
            .process(FinishPasskeySignIn {
                flow: flow.to_owned(),
                credential,
                ip,
                user_agent: None,
            })
            .await
    }

    async fn list(&self, caller: &Caller) -> Vec<PasskeyView> {
        let Subject::Member(member) = caller.subject() else {
            unreachable!()
        };
        let guard = prove(
            Action::new(caller.clone(), MemberObject(MemberId(member))),
            &self.resolver,
            CheckOrder::Sequential,
        )
        .await
        .unwrap();
        self.passkeys.process(ListPasskeys { guard }).await.unwrap()
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_passkey_signs_its_member_in_without_an_identifier(pool: PgPool) {
    let env = env(pool).await;
    let ip = address();
    let member = seed_member(&env.pool).await;
    let caller = caller(member);
    let mut authenticator = DiscoverableSoftPasskey::new();
    let registered = env.register(&caller, &mut authenticator, "laptop").await;
    assert_eq!(registered.member, member);
    assert_eq!(registered.name, "laptop");
    assert_eq!(registered.last_used_at, None);

    let Started { flow, step } = env
        .sign_in
        .process(StartSignIn {
            identifier: None,
            return_to: None,
            ip,
        })
        .await
        .unwrap();
    assert!(
        step.methods()
            .contains(&auth::utils::method::SignInMethod::Passkey)
    );

    // A forged answer fails, and uses up the challenge it answered.
    let genuine = env.answer(&flow, &mut authenticator).await;
    let mut forged: serde_json::Value = serde_json::from_str(&genuine).unwrap();
    forged["response"]["signature"] = "AAAA".into();
    assert_eq!(
        env.finish(&flow, forged.to_string(), ip).await.unwrap(),
        Reported::Rejected
    );
    assert!(matches!(
        env.finish(&flow, genuine, ip).await,
        Err(PasskeyError::NoCeremony)
    ));

    let genuine = env.answer(&flow, &mut authenticator).await;
    assert_eq!(
        env.finish(&flow, genuine.clone(), ip).await.unwrap(),
        Reported::Accepted(Step::Complete)
    );
    // A replay finds a flow that takes no more passkeys.
    assert!(matches!(
        env.finish(&flow, genuine, ip).await,
        Err(PasskeyError::SignIn(SignInError::MethodNotOffered))
    ));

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
    assert_eq!(session.methods, vec![AuthMethod::Passkey]);
    let listed = env.list(&caller).await;
    assert_eq!(listed.len(), 1);
    assert!(listed[0].last_used_at.is_some());
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_invited_member_enrols_a_passkey_and_is_signed_in(pool: PgPool) {
    let env = env(pool).await;
    let ip = address();
    let invited = seed_invited(&env.pool).await;
    let username = format!("u{}", &Uuid::new_v4().simple().to_string()[..12]);

    let StartedEnrolment { flow, enrolment } = env
        .sign_in
        .process(StartEnrolment {
            member: invited,
            return_to: None,
            ip,
        })
        .await
        .unwrap();
    // Nothing is offered before the member has a username.
    assert_eq!(enrolment.step, Step::Primary(Vec::new()));
    assert!(matches!(
        env.passkeys
            .process(StartPasskeyEnrolment { flow: flow.clone() })
            .await,
        Err(PasskeyError::SignIn(SignInError::MethodNotOffered))
    ));

    let named = env
        .sign_in
        .process(NameEnrolment {
            flow: flow.clone(),
            username: Some(VALID_USERNAME.prove(username.clone()).unwrap()),
            display_name: None,
        })
        .await
        .unwrap();
    assert_eq!(named.username.as_deref(), Some(username.as_str()));
    assert!(named.step.methods().contains(&SignInMethod::Passkey));

    let mut authenticator = DiscoverableSoftPasskey::new();
    let options = env
        .passkeys
        .process(StartPasskeyEnrolment { flow: flow.clone() })
        .await
        .unwrap();
    let options: CreationChallengeResponse = serde_json::from_str(&options).unwrap();
    let answer = authenticator
        .do_registration(Url::parse(ORIGIN).unwrap(), options)
        .unwrap();
    let reported = env
        .passkeys
        .process(FinishPasskeyEnrolment {
            flow: flow.clone(),
            name: VALID_CREDENTIAL_NAME.prove("Passkey".to_owned()).unwrap(),
            credential: serde_json::to_string(&answer).unwrap(),
            ip,
            user_agent: None,
        })
        .await
        .unwrap();
    assert_eq!(reported, Reported::Accepted(Step::Complete));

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
    let (state, username_now, display_name): (String, Option<String>, Option<String>) =
        sqlx::query_as(
            r#"SELECT "state", "username", "display_name" FROM "membership"."member" WHERE "id" = $1"#,
        )
        .bind(invited.0)
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(state, "active");
    assert_eq!(username_now.as_deref(), Some(username.as_str()));
    // Neither picked nor set by the invitation: the username.
    assert_eq!(display_name, Some(username));

    // The passkey signs the member in again, in a flow of its own.
    let Started { flow, .. } = env
        .sign_in
        .process(StartSignIn {
            identifier: None,
            return_to: None,
            ip,
        })
        .await
        .unwrap();
    let answer = env.answer(&flow, &mut authenticator).await;
    assert_eq!(
        env.finish(&flow, answer, ip).await.unwrap(),
        Reported::Accepted(Step::Complete)
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_member_keeps_its_last_passkey(pool: PgPool) {
    let env = env(pool).await;
    let member = seed_member(&env.pool).await;
    let other = seed_member(&env.pool).await;
    let caller = caller(member);
    let phone = env
        .register(&caller, &mut DiscoverableSoftPasskey::new(), "phone")
        .await;
    let laptop = env
        .register(&caller, &mut DiscoverableSoftPasskey::new(), "laptop")
        .await;
    let elsewhere = env
        .register(
            &self::caller(other),
            &mut DiscoverableSoftPasskey::new(),
            "laptop",
        )
        .await;
    let (env, caller) = (&env, &caller);
    let remove = |passkey: Uuid| async move {
        env.passkeys
            .process(RemovePasskey {
                guard: env.stepped_up(caller).await,
                passkey,
            })
            .await
    };

    // Another member's passkey is not the caller's to remove.
    assert!(matches!(
        remove(elsewhere.id).await,
        Err(PasskeyError::Internal(Error::NotFound))
    ));
    remove(phone.id).await.unwrap();
    assert!(matches!(
        remove(laptop.id).await,
        Err(PasskeyError::LastSignInMethod)
    ));
    let left: Vec<Uuid> = env.list(caller).await.iter().map(|p| p.id).collect();
    assert_eq!(left, [laptop.id]);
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
async fn concurrent_removals_leave_one_passkey(pool: PgPool) {
    let env = env(pool).await;
    // A missing lock fails only some interleavings: run several rounds.
    for _ in 0..20 {
        let member = seed_member(&env.pool).await;
        let caller = caller(member);
        let first = seed_passkey(&env.pool, member).await;
        let second = seed_passkey(&env.pool, member).await;
        let (env, caller) = (&env, &caller);
        let remove = |passkey: Uuid| async move {
            env.passkeys
                .process(RemovePasskey {
                    guard: env.stepped_up(caller).await,
                    passkey,
                })
                .await
        };

        // Each alone would be allowed: two remain when it starts.
        let (a, b) = tokio::join!(remove(first), remove(second));
        let refused = [&a, &b]
            .iter()
            .filter(|result| matches!(result, Err(PasskeyError::LastSignInMethod)))
            .count();
        assert_eq!(refused, 1, "{a:?} {b:?}");
        assert!(a.is_ok() || b.is_ok(), "{a:?} {b:?}");
        let left: i64 =
            sqlx::query_scalar(r#"SELECT count(*) FROM "auth"."passkey" WHERE "member_id" = $1"#)
                .bind(member.0)
                .fetch_one(&env.pool)
                .await
                .unwrap();
        assert_eq!(left, 1);
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_passkey_answering_for_another_member_is_rejected(pool: PgPool) {
    let env = env(pool).await;
    let ip = address();
    let member = seed_member(&env.pool).await;
    let other = seed_member(&env.pool).await;
    let mut authenticator = DiscoverableSoftPasskey::new();
    env.register(&caller(member), &mut authenticator, "laptop")
        .await;
    let Started { flow, .. } = env
        .sign_in
        .process(StartSignIn {
            identifier: None,
            return_to: None,
            ip,
        })
        .await
        .unwrap();

    // The user handle isn't signed: an answer naming another member, with
    // a valid signature, must not sign that member in.
    let mut answer: serde_json::Value =
        serde_json::from_str(&env.answer(&flow, &mut authenticator).await).unwrap();
    answer["response"]["userHandle"] = URL_SAFE_NO_PAD.encode(other.0.as_bytes()).into();
    assert_eq!(
        env.finish(&flow, answer.to_string(), ip).await.unwrap(),
        Reported::Rejected
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_use_is_recorded_only_past_the_stored_counter(pool: PgPool) {
    let env = env(pool).await;
    let member = seed_member(&env.pool).await;
    env.register(
        &caller(member),
        &mut DiscoverableSoftPasskey::new(),
        "laptop",
    )
    .await;
    let db: Db<PgSource, ReadWrite> = Db::new(PgSource::new(env.pool.clone()));
    let row = db
        .process(ListPasskeysOfMember { member_id: member })
        .await
        .unwrap()
        .remove(0);
    let record = |stored: i64, used: i64| {
        let (db, row, pool) = (&db, &row, &env.pool);
        async move {
            sqlx::query(r#"UPDATE "auth"."passkey" SET "sign_count" = $2 WHERE "id" = $1"#)
                .bind(row.id)
                .bind(stored)
                .execute(pool)
                .await
                .unwrap();
            db.process(RecordPasskeyUse {
                id: row.id,
                credential: row.credential.clone(),
                sign_count: used,
                backup_eligible: row.backup_eligible,
                backup_state: row.backup_state,
                at: row.created_at,
            })
            .await
            .unwrap()
        }
    };

    // An authenticator without a counter.
    assert!(record(0, 0).await);
    // A counter moving forward, from none or from the last use.
    assert!(record(0, 5).await);
    assert!(record(5, 6).await);
    // A counter that stayed or went back: a cloned authenticator.
    assert!(!record(5, 5).await);
    assert!(!record(5, 4).await);
    assert!(!record(5, 0).await);
}
