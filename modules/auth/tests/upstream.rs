//! Upstream providers: an account signs in only the member it is linked to,
//! a callback finishes only in the browser that began it and only once, an
//! invited member enrols an account, a verified address links only when the
//! provider allows it, and a member keeps its last way to sign in.
//!
//! The provider is a fake OpenID provider served on a loopback port: it
//! publishes discovery, and its token endpoint checks the client's
//! credentials and the PKCE verifier and answers an ID token for whatever
//! account the test "signs in" with.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`, with the stream `IGGY_STREAM`,
//! default `airi`, and the `auth_session`, `auth_sign_in` and
//! `membership_member` topics provisioned). The tests run on the default
//! `@auth/policy`, `@auth/upstream` and `@base/site_metadata`.

use auth::entities::db::upstream_provider::{
    ClientSecret, InsertUpstreamProvider, UpstreamKind, UpstreamProviderId,
};
use auth::services::enrolment::EnrolmentService;
use auth::services::passkey::{PasskeyError, PasskeyService, RemovePasskey};
use auth::services::session::SessionService;
use auth::services::sign_in::{
    CompleteSignIn, FindStep, NameEnrolment, SignInError, SignInService, StartEnrolment,
    StartSignIn, Started, Step,
};
use auth::services::upstream::protocol::ProviderClient;
use auth::services::upstream::{
    Authorization, BeginUpstreamLink, BeginUpstreamSignIn, FinishUpstream, ListUpstreamIdentities,
    UnlinkUpstreamIdentity, UpstreamError, UpstreamService,
};
use axum::extract::State;
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use kanau::processor::Processor;
use membership::services::access::MemberObject;
use membership::services::authz_cache::membership_db;
use membership::services::member::{MemberId, MemberService};
use membership::services::query::MembershipQueryService;
use membership::services::resolver::PermissionResolver;
use membership::utils::text::VALID_USERNAME;
use rebac::{Action, AuthMethod, Caller, Subject};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use type_safe_data::encryption::Key256;
use url::Url;
use uuid::Uuid;
use wakuwaku::deps::iggy::prelude::{Client, IggyClient};
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::{CheckOrder, prove};

const CLIENT_ID: &str = "airi-client";
const CLIENT_SECRET: &str = "airi secret";

/// The account the fake provider signs in, for the code it hands out.
#[derive(Clone)]
struct Account {
    subject: String,
    email: Option<String>,
    email_verified: bool,
}

/// A code the fake provider issued, and what it was issued for.
struct Grant {
    account: Account,
    challenge: String,
    nonce: String,
    redirect_uri: String,
}

#[derive(Clone)]
struct Provider {
    issuer: String,
    grants: Arc<Mutex<HashMap<String, Grant>>>,
}

async fn discovery(State(provider): State<Provider>) -> Json<serde_json::Value> {
    let issuer = &provider.issuer;
    Json(serde_json::json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/authorize"),
        "token_endpoint": format!("{issuer}/token"),
        "token_endpoint_auth_methods_supported": ["client_secret_basic"],
    }))
}

async fn token(
    State(provider): State<Provider>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Result<Json<serde_json::Value>, axum::http::StatusCode> {
    let refused = axum::http::StatusCode::BAD_REQUEST;
    let basic = format!(
        "Basic {}",
        STANDARD.encode(format!("{CLIENT_ID}:{}", CLIENT_SECRET.replace(' ', "+")))
    );
    if headers.get("authorization").and_then(|v| v.to_str().ok()) != Some(basic.as_str()) {
        return Err(axum::http::StatusCode::UNAUTHORIZED);
    }
    let code = form.get("code").ok_or(refused)?;
    let grant = provider
        .grants
        .lock()
        .unwrap()
        .remove(code)
        .ok_or(refused)?;
    let verifier = form.get("code_verifier").ok_or(refused)?;
    if URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())) != grant.challenge
        || form.get("redirect_uri") != Some(&grant.redirect_uri)
        || form.get("grant_type").map(String::as_str) != Some("authorization_code")
    {
        return Err(refused);
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let claims = serde_json::json!({
        "iss": provider.issuer,
        "sub": grant.account.subject,
        "aud": CLIENT_ID,
        "exp": now + 300,
        "iat": now,
        "nonce": grant.nonce,
        "email": grant.account.email,
        "email_verified": grant.account.email_verified,
        "name": "Ann Upstream",
    });
    let encode = |value: serde_json::Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let id_token = format!(
        "{}.{}.sig",
        encode(serde_json::json!({"alg": "RS256"})),
        encode(claims)
    );
    Ok(Json(serde_json::json!({
        "access_token": "access",
        "token_type": "Bearer",
        "id_token": id_token,
    })))
}

/// Serve a fake OpenID provider on a free loopback port.
async fn serve_provider() -> Provider {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let provider = Provider {
        issuer: format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port()),
        grants: Arc::default(),
    };
    let router = Router::new()
        .route("/.well-known/openid-configuration", get(discovery))
        .route("/token", post(token))
        .with_state(provider.clone());
    tokio::spawn(async move { axum::serve(listener, router).await });
    provider
}

impl Provider {
    /// The visitor signs in at the provider as `account`: the code the
    /// provider sends back with the request's `state`.
    fn approve(&self, authorization: &Authorization, account: &Account) -> (String, String) {
        let url = Url::parse(&authorization.url).unwrap();
        let get = |name: &str| {
            url.query_pairs()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.into_owned())
                .unwrap()
        };
        assert_eq!(get("code_challenge_method"), "S256");
        assert_eq!(get("client_id"), CLIENT_ID);
        let code = format!("code-{}", Uuid::new_v4().simple());
        self.grants.lock().unwrap().insert(
            code.clone(),
            Grant {
                account: account.clone(),
                challenge: get("code_challenge"),
                nonce: get("nonce"),
                redirect_uri: get("redirect_uri"),
            },
        );
        (get("state"), code)
    }
}

struct Env {
    pool: PgPool,
    resolver: PermissionResolver,
    sign_in: SignInService,
    passkeys: PasskeyService,
    upstream: UpstreamService,
    provider: Provider,
    key: Key256,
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
    let enrolments = EnrolmentService::new(membership.clone(), members);
    let key = Key256::from([7; 32]);
    Env {
        passkeys: PasskeyService::new(
            Db::new(PgSource::new(pool.clone())),
            redis.clone(),
            config.clone(),
            sign_in.clone(),
            membership.clone(),
            enrolments.clone(),
            publisher.clone(),
        ),
        upstream: UpstreamService::new(
            Db::new(PgSource::new(pool.clone())),
            redis,
            config,
            sign_in.clone(),
            membership,
            enrolments,
            ProviderClient::new().unwrap(),
            Some(Arc::new(key.clone())),
            publisher,
        ),
        sign_in,
        resolver,
        provider: serve_provider().await,
        key,
        pool,
    }
}

/// A client address no other test run used, give or take.
fn address() -> IpAddr {
    let [a, b, c, ..] = Uuid::new_v4().into_bytes();
    IpAddr::V4(Ipv4Addr::new(10, a, b, c))
}

/// A member in `state` with a username no other test run used (none for
/// an invited one).
async fn seed_member(pool: &PgPool, state: &str) -> MemberId {
    let id = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO "membership"."subject" ("id", "kind") VALUES ($1, 'member')"#)
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    let active = state == "active";
    sqlx::query(
        r#"INSERT INTO "membership"."member" ("id", "state", "username", "display_name")
           VALUES ($1, $2, $3, $4)"#,
    )
    .bind(id)
    .bind(state)
    .bind(active.then(|| format!("u{}", Uuid::new_v4().simple())))
    .bind(active.then_some("Ann"))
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
        vec![AuthMethod::Password],
    )
}

fn account(subject: &str) -> Account {
    Account {
        subject: subject.to_owned(),
        email: None,
        email_verified: false,
    }
}

impl Env {
    /// A provider pointing at the fake one.
    async fn seed_provider(&self, link_by_verified_email: bool) -> UpstreamProviderId {
        let id = UpstreamProviderId::generate();
        let client_secret = ClientSecret::encrypt(
            &self.key,
            CLIENT_SECRET,
            &id.client_secret_associated_data(),
        )
        .unwrap();
        Db::<PgSource, ReadWrite>::new(PgSource::new(self.pool.clone()))
            .process(InsertUpstreamProvider {
                id,
                kind: UpstreamKind::Oidc,
                display_name: "Club".to_owned(),
                issuer: Some(self.provider.issuer.clone()),
                client_id: CLIENT_ID.to_owned(),
                client_secret,
                link_by_verified_email,
                enabled: true,
                at: {
                    let now = time::OffsetDateTime::now_utc();
                    time::PrimitiveDateTime::new(now.date(), now.time())
                },
            })
            .await
            .unwrap();
        id
    }

    async fn start(&self, ip: IpAddr) -> String {
        let Started { flow, .. } = self
            .sign_in
            .process(StartSignIn {
                identifier: None,
                return_to: None,
                ip,
            })
            .await
            .unwrap();
        flow
    }

    async fn begin(&self, flow: &str, provider: UpstreamProviderId, ip: IpAddr) -> Authorization {
        self.upstream
            .process(BeginUpstreamSignIn {
                flow: flow.to_owned(),
                provider,
                return_to: "/sign-in".to_owned(),
                ip,
            })
            .await
            .unwrap()
    }

    /// The provider sends the browser holding `binding` back.
    async fn callback(&self, state: &str, code: &str, binding: &str) -> String {
        self.upstream
            .process(FinishUpstream {
                state: Some(state.to_owned()),
                code: Some(code.to_owned()),
                binding: Some(binding.to_owned()),
                ..FinishUpstream::default()
            })
            .await
            .unwrap()
    }

    /// Sign in at `provider` as `account`, in `flow` or else a new one:
    /// where the callback sent the browser, and the flow.
    async fn sign_in_as(
        &self,
        provider: UpstreamProviderId,
        account: &Account,
        flow: Option<String>,
    ) -> (String, String) {
        let ip = address();
        let flow = match flow {
            Some(flow) => flow,
            None => self.start(ip).await,
        };
        let authorization = self.begin(&flow, provider, ip).await;
        let (state, code) = self.provider.approve(&authorization, account);
        (
            self.callback(&state, &code, &authorization.binding).await,
            flow,
        )
    }

    async fn stepped_up(&self, member: MemberId) -> auth::services::SteppedUpGuard {
        prove(
            Action::new(caller(member), MemberObject(member)),
            &self.resolver,
            CheckOrder::Sequential,
        )
        .await
        .unwrap()
    }

    async fn link(
        &self,
        member: MemberId,
        provider: UpstreamProviderId,
        account: &Account,
    ) -> String {
        let authorization = self
            .upstream
            .process(BeginUpstreamLink {
                guard: self.stepped_up(member).await,
                provider,
                return_to: "/account".to_owned(),
            })
            .await
            .unwrap();
        let (state, code) = self.provider.approve(&authorization, account);
        self.callback(&state, &code, &authorization.binding).await
    }

    async fn identities(&self, member: MemberId) -> Vec<Uuid> {
        let guard = prove(
            Action::new(caller(member), MemberObject(member)),
            &self.resolver,
            CheckOrder::Sequential,
        )
        .await
        .unwrap();
        self.upstream
            .process(ListUpstreamIdentities { guard })
            .await
            .unwrap()
            .into_iter()
            .map(|identity| identity.id)
            .collect()
    }

    async fn complete(&self, flow: String) -> MemberId {
        let completed = self
            .sign_in
            .process(CompleteSignIn {
                flow,
                ip: address(),
                user_agent: None,
            })
            .await
            .unwrap();
        let session = completed.session.unwrap().session;
        assert_eq!(session.methods, vec![AuthMethod::Upstream]);
        session.member
    }
}

const SIGN_IN_PAGE: &str = "http://localhost:5173/sign-in";

#[sqlx::test(migrations = "../../migrations")]
async fn a_linked_account_signs_in_its_member_and_no_one_else(pool: PgPool) {
    let env = env(pool).await;
    let provider = env.seed_provider(false).await;
    let member = seed_member(&env.pool, "active").await;
    let ann = account("ann");

    // No link: the account signs nobody in.
    let (location, flow) = env.sign_in_as(provider, &ann, None).await;
    assert_eq!(location, format!("{SIGN_IN_PAGE}?upstream=rejected"));
    assert!(matches!(
        env.sign_in.process(FindStep { flow }).await.unwrap(),
        Step::Primary(_)
    ));

    assert_eq!(
        env.link(member, provider, &ann).await,
        "http://localhost:5173/account?upstream=accepted"
    );
    // An account links to one member only.
    let other = seed_member(&env.pool, "active").await;
    assert_eq!(
        env.link(other, provider, &ann).await,
        "http://localhost:5173/account?upstream=taken"
    );

    let (location, flow) = env.sign_in_as(provider, &ann, None).await;
    assert_eq!(location, format!("{SIGN_IN_PAGE}?upstream=accepted"));
    assert_eq!(env.complete(flow).await, member);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_callback_finishes_only_in_its_browser_and_once(pool: PgPool) {
    let env = env(pool).await;
    let provider = env.seed_provider(false).await;
    let member = seed_member(&env.pool, "active").await;
    let ann = account("ann");
    env.link(member, provider, &ann).await;

    let ip = address();
    let flow = env.start(ip).await;
    let authorization = env.begin(&flow, provider, ip).await;
    let (state, code) = env.provider.approve(&authorization, &ann);
    let failed = "http://localhost:5173/?upstream=failed";

    // A valid `state` in another browser, or in none, finishes nothing...
    let elsewhere = env.begin(&flow, provider, ip).await;
    assert_eq!(
        env.callback(&state, &code, &elsewhere.binding).await,
        failed
    );
    assert_eq!(
        env.upstream
            .process(FinishUpstream {
                state: Some(state.clone()),
                code: Some(code.clone()),
                ..FinishUpstream::default()
            })
            .await
            .unwrap(),
        failed
    );
    // ...and leaves it to the browser that began it.
    assert_eq!(
        env.callback(&state, &code, &authorization.binding).await,
        format!("{SIGN_IN_PAGE}?upstream=accepted")
    );
    // It works once.
    assert_eq!(
        env.callback(&state, &code, &authorization.binding).await,
        failed
    );
    assert_eq!(env.complete(flow).await, member);
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_invited_member_enrols_its_first_account(pool: PgPool) {
    let env = env(pool).await;
    let provider = env.seed_provider(false).await;
    let invited = seed_member(&env.pool, "invited").await;
    let username = format!("u{}", &Uuid::new_v4().simple().to_string()[..12]);

    // An active member can't be enrolled.
    let active = seed_member(&env.pool, "active").await;
    let refused = env
        .sign_in
        .process(StartEnrolment {
            member: active,
            return_to: None,
            ip: address(),
        })
        .await;
    assert!(matches!(
        refused,
        Err(SignInError::Internal(base::Error::InvalidInput))
    ));

    let flow = env
        .sign_in
        .process(StartEnrolment {
            member: invited,
            return_to: None,
            ip: address(),
        })
        .await
        .unwrap()
        .flow;
    env.sign_in
        .process(NameEnrolment {
            flow: flow.clone(),
            username: Some(VALID_USERNAME.prove(username.clone()).unwrap()),
            display_name: None,
        })
        .await
        .unwrap();
    let (location, flow) = env.sign_in_as(provider, &account("ann"), Some(flow)).await;
    assert_eq!(location, format!("{SIGN_IN_PAGE}?upstream=accepted"));
    assert_eq!(env.complete(flow).await, invited);
    let (state, username_now, display_name): (String, Option<String>, Option<String>) =
        sqlx::query_as(
            r#"SELECT "state", "username", "display_name" FROM "membership"."member" WHERE "id" = $1"#,
        )
        .bind(invited.0)
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(state, "active");
    assert_eq!(username_now, Some(username));
    // Neither picked nor set by the invitation: the account's name.
    assert_eq!(display_name.as_deref(), Some("Ann Upstream"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_an_address_both_sides_verified_links_and_only_if_allowed(pool: PgPool) {
    let env = env(pool).await;
    let allowing = env.seed_provider(true).await;
    let refusing = env.seed_provider(false).await;
    let member = seed_member(&env.pool, "active").await;
    let address_of = |local: &str| format!("{local}-{}@example.com", Uuid::new_v4().simple());
    let (verified, unverified) = (address_of("ann"), address_of("ann-old"));
    for (address, is_verified) in [(&verified, true), (&unverified, false)] {
        sqlx::query(
            r#"INSERT INTO "membership"."contact_address" ("id", "member_id", "address", "verified")
               VALUES ($1, $2, $3, $4)"#,
        )
        .bind(Uuid::now_v7())
        .bind(member.0)
        .bind(address)
        .bind(is_verified)
        .execute(&env.pool)
        .await
        .unwrap();
    }
    let with = |subject: &str, email: &str, email_verified| Account {
        subject: subject.to_owned(),
        email: Some(email.to_owned()),
        email_verified,
    };

    for (provider, account) in [
        // The provider didn't verify it.
        (allowing, with("a", &verified, false)),
        // The directory didn't.
        (allowing, with("b", &unverified, true)),
        // The provider doesn't allow it.
        (refusing, with("c", &verified, true)),
    ] {
        let (location, _) = env.sign_in_as(provider, &account, None).await;
        assert_eq!(location, format!("{SIGN_IN_PAGE}?upstream=rejected"));
    }
    assert!(env.identities(member).await.is_empty());

    let (location, flow) = env
        .sign_in_as(allowing, &with("d", &verified, true), None)
        .await;
    assert_eq!(location, format!("{SIGN_IN_PAGE}?upstream=accepted"));
    assert_eq!(env.complete(flow).await, member);
    assert_eq!(env.identities(member).await.len(), 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_member_keeps_its_last_way_to_sign_in(pool: PgPool) {
    let env = env(pool).await;
    let provider = env.seed_provider(false).await;
    let member = seed_member(&env.pool, "active").await;
    env.link(member, provider, &account("ann")).await;
    env.link(member, provider, &account("ann-2")).await;
    let links = env.identities(member).await;
    assert_eq!(links.len(), 2);
    let env = &env;
    let unlink = |identity: Uuid| async move {
        env.upstream
            .process(UnlinkUpstreamIdentity {
                guard: env.stepped_up(member).await,
                identity,
            })
            .await
    };

    unlink(links[0]).await.unwrap();
    assert!(matches!(
        unlink(links[1]).await,
        Err(UpstreamError::LastSignInMethod)
    ));

    // With a passkey too, the link can go, and then the passkey can't; with
    // the link, the passkey can.
    let passkey = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO "auth"."passkey" ("id", "member_id", "credential_id", "credential",
                "name", "sign_count", "backup_eligible", "backup_state")
           VALUES ($1, $2, $3, '{}', 'key', 0, false, false)"#,
    )
    .bind(passkey)
    .bind(member.0)
    .bind(passkey.as_bytes().as_slice())
    .execute(&env.pool)
    .await
    .unwrap();
    let remove = || async move {
        env.passkeys
            .process(RemovePasskey {
                guard: env.stepped_up(member).await,
                passkey,
            })
            .await
    };
    unlink(links[1]).await.unwrap();
    assert!(matches!(
        remove().await,
        Err(PasskeyError::LastSignInMethod)
    ));
    env.link(member, provider, &account("ann")).await;
    remove().await.unwrap();
}
