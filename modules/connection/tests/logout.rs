//! RP-initiated and back-channel logout end to end: an ID token hint that
//! ends the session at once, the confirmation page's request, a
//! post-logout redirect URI that is not registered, and delivering logout
//! tokens with retries.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`, with the stream `IGGY_STREAM`,
//! default `airi`, and the topics provisioned). The configuration keeps its
//! defaults: Redis is shared by every test database.

use auth::services::authenticate::Authenticator;
use auth::services::secret::ServiceAccountSecretService;
use auth::services::session::{CreateSession, KeepSessionAlive, SessionService};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Form, Router};
use base::Error;
use base::config::SiteMetadataConfig;
use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use connection::entities::db::application::ApplicationId;
use connection::entities::redis::authorization::CodeState;
use connection::services::application_resource;
use connection::services::authorization_code::{AuthorizationCodeService, IssueCode};
use connection::services::backchannel::{
    BackChannelClient, BackChannelLogoutService, SendBackChannelLogout,
};
use connection::services::claims::{ClaimsService, NoExtraClaims};
use connection::services::client_secret::ClientSecretService;
use connection::services::logout::{AnswerLogout, BeginLogout, DescribeLogout, LogoutService};
use connection::services::signing_key::SigningKeyService;
use connection::services::token::{ExchangeToken, IssuedTokens, TokenService};
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::permissions::WriteAccessRules;
use membership::services::access::{OwnerOr, ResourceObject};
use membership::services::access_rule::{
    AccessRuleService, CreateAccessRule, ResourceAccessService, SetAccessRule,
};
use membership::services::authz_cache::membership_db;
use membership::services::permission_sync::{PermissionSyncService, SyncPermissions};
use membership::services::query::MembershipQueryService;
use membership::services::resolver::PermissionResolver;
use rebac::{Action, AuthMethod, Caller, Subject};
use serde_json::Value;
use sqlx::PgPool;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use uuid::Uuid;
use wakuwaku::deps::iggy::prelude::{Client, IggyClient};
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadOnly, ReadWrite};
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::{CheckOrder, prove};

const IDENTITY_ADMIN_ROLE: &str = "00000000-0000-7000-8000-000000000002";
/// The PKCE example of RFC 7636 Appendix B.
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
const REDIRECT_URI: &str = "https://rp.example/cb";
const LOGGED_OUT_URI: &str = "https://rp.example/logged-out";

struct Env {
    pool: PgPool,
    resolver: PermissionResolver,
    sessions: SessionService,
    access: ResourceAccessService,
    rules: AccessRuleService,
    codes: AuthorizationCodeService,
    tokens: TokenService,
    logout: LogoutService,
    backchannel: BackChannelLogoutService,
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
    let resolver = PermissionResolver::new(
        Db::<PgSource, ReadOnly>::new(PgSource::new(pool.clone())),
        redis.clone(),
    );
    let db = membership_db(Db::new(PgSource::new(pool.clone())), redis.clone());
    PermissionSyncService::new(db.clone())
        .process(SyncPermissions {
            specs: membership::permissions::PERMISSIONS.to_vec(),
        })
        .await
        .unwrap();
    let pg = || Db::<PgSource, ReadWrite>::new(PgSource::new(pool.clone()));
    let config = ConfigLoader::new(Db::new(PgSource::new(pool.clone())), redis.clone());
    let sessions = SessionService::new(pg(), redis.clone(), publisher.clone(), config.clone());
    let authenticator = Authenticator::new(
        sessions.clone(),
        ServiceAccountSecretService::new(pg(), redis.clone(), publisher.clone()),
        resolver.clone(),
        config.clone(),
    );
    let access = ResourceAccessService::new(db.clone(), resolver.clone());
    let codes = AuthorizationCodeService::new(redis.clone());
    let keys = SigningKeyService::new(pg(), redis.clone(), config.clone());
    let claims = ClaimsService::new(
        MembershipQueryService::new(Db::<PgSource, ReadOnly>::new(PgSource::new(pool.clone()))),
        Arc::new(NoExtraClaims),
    );
    Env {
        tokens: TokenService::new(
            pg(),
            config.clone(),
            ClientSecretService::new(pg(), publisher),
            codes.clone(),
            keys.clone(),
            authenticator.clone(),
            sessions.clone(),
            access.clone(),
            claims,
        ),
        logout: LogoutService::new(
            pg(),
            redis,
            config.clone(),
            keys.clone(),
            authenticator,
            sessions.clone(),
        ),
        backchannel: BackChannelLogoutService::new(
            pg(),
            config,
            keys,
            BackChannelClient::new().unwrap(),
        ),
        rules: AccessRuleService::new(db),
        codes,
        access,
        sessions,
        resolver,
        pool,
    }
}

/// An active member named `username`.
async fn member(pool: &PgPool, username: &str) -> MemberId {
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

#[allow(clippy::disallowed_methods)]
fn caller(member: MemberId, session: Uuid) -> Caller {
    Caller::new(
        Subject::Member(member.0),
        session,
        SystemTime::now(),
        vec![AuthMethod::Passkey],
    )
}

/// A public, first-party client named `RP` that admits every member, with
/// the post-logout redirect URI [`LOGGED_OUT_URI`] and the back-channel
/// logout URI `backchannel`.
async fn application(env: &Env, backchannel: Option<&str>) -> ApplicationId {
    let id = ApplicationId(Uuid::now_v7());
    sqlx::query(
        r#"INSERT INTO "connection"."application" ("id", "name", "protocol")
           VALUES ($1, 'RP', 'oidc')"#,
    )
    .bind(id.0)
    .execute(&env.pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "connection"."oidc_client"
               ("application_id", "client_type", "redirect_uris",
                "post_logout_redirect_uris", "allowed_scopes", "access_token_lifetime_secs",
                "id_token_lifetime_secs", "refresh_token_lifetime_secs", "consent_policy",
                "backchannel_logout_uri")
           VALUES ($1, 'public', ARRAY[$2], ARRAY[$3], ARRAY['openid', 'offline_access'],
                   3600, 3600, 2592000, 'first_party', $4)"#,
    )
    .bind(id.0)
    .bind(REDIRECT_URI)
    .bind(LOGGED_OUT_URI)
    .bind(backchannel)
    .execute(&env.pool)
    .await
    .unwrap();
    env.access
        .process(CreateAccessRule {
            resource: application_resource(id),
            owner: None,
        })
        .await
        .unwrap();
    let admin = member(&env.pool, &format!("admin-{}", Uuid::now_v7().simple())).await;
    sqlx::query(
        r#"INSERT INTO "membership"."organization_role_grant"
               ("id", "role_id", "role_kind", "subject_id", "subject_kind")
           SELECT $1, "id", "kind", $3, 'member' FROM "membership"."role" WHERE "id" = $2::uuid"#,
    )
    .bind(Uuid::now_v7())
    .bind(IDENTITY_ADMIN_ROLE)
    .bind(admin.0)
    .execute(&env.pool)
    .await
    .unwrap();
    let guard = prove::<_, OwnerOr<WriteAccessRules, ResourceObject>>(
        Action::new(
            caller(admin, Uuid::now_v7()),
            ResourceObject(application_resource(id)),
        ),
        &env.resolver,
        CheckOrder::Sequential,
    )
    .await
    .unwrap();
    env.rules
        .process(SetAccessRule {
            guard,
            everyone: true,
            groups: Vec::new(),
            roles: Vec::new(),
        })
        .await
        .unwrap();
    id
}

/// A fresh session of `member`: its ID and token.
async fn sign_in(env: &Env, member: MemberId) -> (Uuid, String) {
    let created = env
        .sessions
        .process(CreateSession {
            member,
            methods: vec![AuthMethod::Passkey],
            ip: None,
            user_agent: None,
        })
        .await
        .unwrap();
    (created.session.id, created.token)
}

fn form(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

/// The tokens of a code for `member`'s `session` to `application`, with
/// `openid` and `offline_access`.
async fn redeem(
    env: &Env,
    application: ApplicationId,
    member: MemberId,
    session: Uuid,
) -> IssuedTokens {
    let code = env
        .codes
        .process(IssueCode {
            grant: CodeState {
                grant_id: Uuid::now_v7(),
                application_id: application.0,
                redirect_uri: REDIRECT_URI.to_owned(),
                code_challenge: Some(CHALLENGE.to_owned()),
                scopes: vec!["offline_access".to_owned(), "openid".to_owned()],
                nonce: None,
                member_id: member.0,
                session_id: session,
                auth_time_unix_ms: 1_764_000_000_000,
                auth_methods: vec!["passkey".to_owned()],
            },
        })
        .await
        .unwrap();
    let client_id = application.0.to_string();
    env.tokens
        .process(ExchangeToken {
            params: form(&[
                ("grant_type", "authorization_code"),
                ("client_id", &client_id),
                ("code", &code),
                ("redirect_uri", REDIRECT_URI),
                ("code_verifier", VERIFIER),
            ]),
            authorization: None,
        })
        .await
        .unwrap()
}

async fn begin(env: &Env, pairs: &[(&str, &str)], session_token: Option<&str>) -> String {
    env.logout
        .process(BeginLogout {
            params: form(pairs),
            session_token: session_token.map(str::to_owned),
        })
        .await
        .unwrap()
}

async fn is_live(env: &Env, session: Uuid) -> bool {
    env.sessions
        .process(KeepSessionAlive { id: session })
        .await
        .unwrap()
}

fn web_origin() -> String {
    SiteMetadataConfig::default().web_origin.as_str().to_owned()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_hint_for_the_browsers_session_ends_it_at_once(pool: PgPool) {
    let env = env(pool).await;
    let application = application(&env, None).await;
    let alice = member(&env.pool, "alice").await;
    let (session, token) = sign_in(&env, alice).await;
    let issued = redeem(&env, application, alice, session).await;
    let id_token = issued.id_token.unwrap();

    let location = begin(
        &env,
        &[
            ("id_token_hint", &id_token),
            ("post_logout_redirect_uri", LOGGED_OUT_URI),
            ("state", "xyz"),
        ],
        Some(&token),
    )
    .await;
    assert_eq!(location, format!("{LOGGED_OUT_URI}?state=xyz"));
    assert!(!is_live(&env, session).await);

    let client_id = application.0.to_string();
    let refreshed = env
        .tokens
        .process(ExchangeToken {
            params: form(&[
                ("grant_type", "refresh_token"),
                ("client_id", &client_id),
                ("refresh_token", &issued.refresh_token.unwrap()),
            ]),
            authorization: None,
        })
        .await;
    assert_eq!(refreshed.unwrap_err().code(), "invalid_grant");
}

#[sqlx::test(migrations = "../../migrations")]
async fn without_a_hint_the_member_confirms(pool: PgPool) {
    let env = env(pool).await;
    let application = application(&env, None).await;
    let alice = member(&env.pool, "alice").await;
    let (session, token) = sign_in(&env, alice).await;
    let client_id = application.0.to_string();

    let location = begin(&env, &[("client_id", &client_id)], Some(&token)).await;
    let prefix = format!("{}/oauth/sign-out?request=", web_origin());
    let request = location.strip_prefix(&prefix).unwrap().to_owned();
    assert!(request.starts_with("lgr_"));
    assert!(is_live(&env, session).await);

    let description = env
        .logout
        .process(DescribeLogout {
            request: request.clone(),
        })
        .await
        .unwrap();
    let described = description.application.unwrap();
    assert_eq!(described.id, application);
    assert_eq!(described.name, "RP");

    let answer = |request: String| AnswerLogout {
        request,
        caller: Some(caller(alice, session)),
        confirm: true,
    };
    let done = env.logout.process(answer(request.clone())).await.unwrap();
    assert_eq!(done, format!("{}/sign-in", web_origin()));
    assert!(!is_live(&env, session).await);
    assert!(matches!(
        env.logout.process(answer(request)).await,
        Err(Error::NotFound)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_unregistered_post_logout_redirect_uri_goes_to_the_error_page(pool: PgPool) {
    let env = env(pool).await;
    let application = application(&env, None).await;
    let alice = member(&env.pool, "alice").await;
    let (session, token) = sign_in(&env, alice).await;
    let client_id = application.0.to_string();

    let location = begin(
        &env,
        &[
            ("client_id", &client_id),
            ("post_logout_redirect_uri", "https://evil.example/"),
        ],
        Some(&token),
    )
    .await;
    assert!(location.ends_with("/oauth/error?error=invalid_post_logout_redirect_uri"));
    assert!(is_live(&env, session).await);
}

/// A relying party's back-channel logout endpoint: records each
/// `logout_token` and answers with the status set.
#[derive(Clone)]
struct Receiver {
    status: Arc<AtomicU16>,
    tokens: Arc<Mutex<Vec<String>>>,
}

async fn receive(
    State(receiver): State<Receiver>,
    Form(params): Form<Vec<(String, String)>>,
) -> StatusCode {
    if let Some((_, token)) = params.into_iter().find(|(name, _)| name == "logout_token") {
        receiver.tokens.lock().unwrap().push(token);
    }
    StatusCode::from_u16(receiver.status.load(Ordering::SeqCst)).unwrap()
}

/// The applications session `session` signed in to.
async fn session_applications(pool: &PgPool, session: Uuid) -> Vec<Uuid> {
    sqlx::query_scalar(
        r#"SELECT "application_id" FROM "connection"."session_application"
           WHERE "session_id" = $1 ORDER BY "application_id""#,
    )
    .bind(session)
    .fetch_all(pool)
    .await
    .unwrap()
}

fn jwt_part(jwt: &str, index: usize) -> Value {
    let part = jwt.split('.').nth(index).unwrap();
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(part).unwrap()).unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn logout_tokens_are_sent_and_failed_ones_retried(pool: PgPool) {
    let env = env(pool).await;
    let receiver = Receiver {
        status: Arc::new(AtomicU16::new(500)),
        tokens: Arc::new(Mutex::new(Vec::new())),
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = Router::new()
        .route("/logout", post(receive))
        .with_state(receiver.clone());
    tokio::spawn(async move { axum::serve(listener, app).await });

    let uri = format!("http://127.0.0.1:{port}/logout");
    let with_uri = application(&env, Some(&uri)).await;
    let without_uri = application(&env, None).await;
    let alice = member(&env.pool, "alice").await;
    let (session, _) = sign_in(&env, alice).await;
    let (other_session, _) = sign_in(&env, alice).await;
    redeem(&env, with_uri, alice, session).await;
    redeem(&env, without_uri, alice, session).await;
    redeem(&env, with_uri, alice, other_session).await;
    let send = || SendBackChannelLogout {
        session_id: session,
        member_id: alice.0,
    };

    let failed = env.backchannel.process(send()).await;
    assert!(matches!(failed, Err(Error::Io(_))));
    assert_eq!(session_applications(&env.pool, session).await, [with_uri.0]);

    receiver.status.store(200, Ordering::SeqCst);
    env.backchannel.process(send()).await.unwrap();
    assert!(session_applications(&env.pool, session).await.is_empty());
    assert_eq!(
        session_applications(&env.pool, other_session).await,
        [with_uri.0]
    );

    let tokens = receiver.tokens.lock().unwrap().clone();
    assert_eq!(tokens.len(), 2);
    let token = tokens.last().unwrap();
    assert_eq!(jwt_part(token, 0)["typ"], "logout+jwt");
    let claims = jwt_part(token, 1);
    assert_eq!(claims["sid"], session.to_string());
    assert_eq!(claims["sub"], alice.0.to_string());
    assert_eq!(claims["aud"], with_uri.0.to_string());
    assert!(claims["events"]["http://schemas.openid.net/event/backchannel-logout"].is_object());
}
