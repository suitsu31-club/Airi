//! The authorization endpoint end to end: sign-in, the access rule,
//! consent, codes, `prompt=none`, and a redirect URI that does not match.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`, with the stream `IGGY_STREAM`,
//! default `airi`, and the `auth_*` topics provisioned). The configuration
//! keeps its defaults: Redis is shared by every test database.

use auth::services::authenticate::Authenticator;
use auth::services::secret::ServiceAccountSecretService;
use auth::services::session::{CreateSession, SessionService};
use base::Error;
use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use connection::entities::db::application::ApplicationId;
use connection::services::application_resource;
use connection::services::authorization::{
    AnswerConsent, AuthorizationService, BeginAuthorization, Next, NextKind,
};
use connection::services::authorization_code::AuthorizationCodeService;
use connection::services::portal::{ListConsents, OwnGuard, PortalService, RevokeConsent};
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::permissions::WriteAccessRules;
use membership::services::access::MemberObject;
use membership::services::access::{OwnerOr, ResourceObject};
use membership::services::access_rule::{
    AccessRuleService, CreateAccessRule, ResourceAccessService, SetAccessRule,
};
use membership::services::authz_cache::membership_db;
use membership::services::permission_sync::{PermissionSyncService, SyncPermissions};
use membership::services::resolver::PermissionResolver;
use rebac::{Action, AuthMethod, Caller, IsSelf, Subject};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::SystemTime;
use url::Url;
use uuid::Uuid;
use wakuwaku::deps::iggy::prelude::{Client, IggyClient};
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadOnly, ReadWrite};
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::{CheckOrder, prove};

const IDENTITY_ADMIN_ROLE: &str = "00000000-0000-7000-8000-000000000002";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
const REDIRECT_URI: &str = "https://rp.example/cb";

struct Env {
    pool: PgPool,
    resolver: PermissionResolver,
    sessions: SessionService,
    access: ResourceAccessService,
    rules: AccessRuleService,
    authorization: AuthorizationService,
    portal: PortalService,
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
    let config = ConfigLoader::new(Db::new(PgSource::new(pool.clone())), redis.clone());
    let sessions = SessionService::new(
        Db::new(PgSource::new(pool.clone())),
        redis.clone(),
        publisher.clone(),
        config.clone(),
    );
    let authenticator = Authenticator::new(
        sessions.clone(),
        ServiceAccountSecretService::new(
            Db::new(PgSource::new(pool.clone())),
            redis.clone(),
            publisher.clone(),
        ),
        resolver.clone(),
        config.clone(),
    );
    let access = ResourceAccessService::new(db.clone(), resolver.clone());
    Env {
        portal: PortalService::new(
            Db::new(PgSource::new(pool.clone())),
            access.clone(),
            publisher,
        ),
        authorization: AuthorizationService::new(
            Db::new(PgSource::new(pool.clone())),
            redis.clone(),
            config,
            authenticator,
            access.clone(),
            AuthorizationCodeService::new(redis),
        ),
        rules: AccessRuleService::new(db),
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

/// A public client allowed `openid` and `profile`, whose access rule (owned
/// by nobody) admits nobody yet.
async fn application(env: &Env, consent_policy: &str) -> ApplicationId {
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
               ("application_id", "client_type", "redirect_uris", "allowed_scopes",
                "access_token_lifetime_secs", "id_token_lifetime_secs",
                "refresh_token_lifetime_secs", "consent_policy")
           VALUES ($1, 'public', ARRAY[$2], ARRAY['openid', 'profile'], 3600, 3600, 2592000, $3)"#,
    )
    .bind(id.0)
    .bind(REDIRECT_URI)
    .bind(consent_policy)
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
    id
}

#[allow(clippy::disallowed_methods)]
fn caller(member: MemberId) -> Caller {
    Caller::new(
        Subject::Member(member.0),
        Uuid::now_v7(),
        SystemTime::now(),
        vec![AuthMethod::Passkey],
    )
}

/// Every active member may use `application`, as an identity admin sets it.
async fn admit_everyone(env: &Env, application: ApplicationId) {
    let admin = member(&env.pool, "admin").await;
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
            caller(admin),
            ResourceObject(application_resource(application)),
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
}

/// A token of a fresh session of `member`.
async fn sign_in(env: &Env, member: MemberId) -> String {
    env.sessions
        .process(CreateSession {
            member,
            methods: vec![AuthMethod::Passkey],
            ip: None,
            user_agent: None,
        })
        .await
        .unwrap()
        .token
}

fn params(application: ApplicationId, extra: &[(&str, &str)]) -> Vec<(String, String)> {
    let client_id = application.0.to_string();
    [
        ("client_id", client_id.as_str()),
        ("redirect_uri", REDIRECT_URI),
        ("response_type", "code"),
        ("scope", "openid profile"),
        ("state", "xyz"),
        ("code_challenge", CHALLENGE),
        ("code_challenge_method", "S256"),
    ]
    .iter()
    .chain(extra)
    .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
    .collect()
}

async fn begin(env: &Env, params: Vec<(String, String)>, token: Option<&str>) -> Next {
    env.authorization
        .process(BeginAuthorization {
            params,
            session_token: token.map(str::to_owned),
        })
        .await
        .unwrap()
}

/// The query parameter `name` of `location`.
fn query(location: &str, name: &str) -> Option<String> {
    Url::parse(location)
        .unwrap()
        .query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

/// The ID of the waiting request a page `location` names.
fn request_id(location: &str) -> String {
    query(location, "request").unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn without_a_session_the_member_signs_in(pool: PgPool) {
    let env = env(pool).await;
    let application = application(&env, "explicit").await;
    let next = begin(&env, params(application, &[]), None).await;
    assert_eq!(next.kind, NextKind::SignIn);
    assert!(
        next.location
            .starts_with("http://localhost:5173/oauth/sign-in?request=azr_"),
        "{}",
        next.location
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_member_the_rule_does_not_admit_is_denied(pool: PgPool) {
    let env = env(pool).await;
    let application = application(&env, "explicit").await;
    let alice = member(&env.pool, "alice").await;
    let token = sign_in(&env, alice).await;
    let next = begin(&env, params(application, &[]), Some(&token)).await;
    assert_eq!(next.kind, NextKind::AccessDenied);
    assert!(
        next.location
            .starts_with("http://localhost:5173/oauth/denied?request=azr_")
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn consent_is_asked_once_then_remembered(pool: PgPool) {
    let env = env(pool).await;
    let application = application(&env, "explicit").await;
    admit_everyone(&env, application).await;
    let alice = member(&env.pool, "alice").await;
    let token = sign_in(&env, alice).await;

    let next = begin(&env, params(application, &[]), Some(&token)).await;
    assert_eq!(next.kind, NextKind::Consent);
    let answered = env
        .authorization
        .process(AnswerConsent {
            request: request_id(&next.location),
            caller: caller(alice),
            approve: true,
        })
        .await
        .unwrap();
    assert_eq!(answered.kind, NextKind::Client);
    assert!(answered.location.starts_with(REDIRECT_URI));
    assert!(
        query(&answered.location, "code")
            .unwrap()
            .starts_with("azc_")
    );
    assert_eq!(query(&answered.location, "state").as_deref(), Some("xyz"));
    assert_eq!(
        query(&answered.location, "iss").as_deref(),
        Some("http://localhost:8000")
    );
    let (scopes,): (Vec<String>,) = sqlx::query_as(
        r#"SELECT "scopes" FROM "connection"."consent"
           WHERE "member_id" = $1 AND "application_id" = $2"#,
    )
    .bind(alice.0)
    .bind(application.0)
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(scopes, ["openid", "profile"]);

    let again = begin(&env, params(application, &[]), Some(&token)).await;
    assert_eq!(again.kind, NextKind::Client);
    assert!(query(&again.location, "code").is_some());
}

/// A guard for `member` acting on its own data.
async fn own(env: &Env, member: MemberId) -> OwnGuard {
    prove::<_, IsSelf<PermissionResolver>>(
        Action::new(caller(member), MemberObject(member)),
        &env.resolver,
        CheckOrder::Sequential,
    )
    .await
    .unwrap()
}

/// `member`, signed in with `token`, consents to `application`.
async fn consent(env: &Env, application: ApplicationId, member: MemberId, token: &str) {
    let next = begin(env, params(application, &[]), Some(token)).await;
    assert_eq!(next.kind, NextKind::Consent);
    env.authorization
        .process(AnswerConsent {
            request: request_id(&next.location),
            caller: caller(member),
            approve: true,
        })
        .await
        .unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_member_lists_and_revokes_its_own_consents(pool: PgPool) {
    let env = env(pool).await;
    let application = application(&env, "explicit").await;
    admit_everyone(&env, application).await;
    let alice = member(&env.pool, "alice").await;
    let bob = member(&env.pool, "bob").await;
    let alice_token = sign_in(&env, alice).await;
    let bob_token = sign_in(&env, bob).await;
    consent(&env, application, alice, &alice_token).await;
    consent(&env, application, bob, &bob_token).await;

    let consents = env
        .portal
        .process(ListConsents {
            guard: own(&env, alice).await,
        })
        .await
        .unwrap();
    assert_eq!(consents.len(), 1);
    assert_eq!(consents[0].application_id, application);
    assert_eq!(consents[0].application_name, "RP");
    assert_eq!(consents[0].scopes, ["openid", "profile"]);

    env.portal
        .process(RevokeConsent {
            guard: own(&env, alice).await,
            application,
        })
        .await
        .unwrap();
    let next = begin(&env, params(application, &[]), Some(&alice_token)).await;
    assert_eq!(next.kind, NextKind::Consent);
    let again = env
        .portal
        .process(RevokeConsent {
            guard: own(&env, alice).await,
            application,
        })
        .await;
    assert!(matches!(again, Err(Error::NotFound)));
    let bobs = env
        .portal
        .process(ListConsents {
            guard: own(&env, bob).await,
        })
        .await
        .unwrap();
    assert_eq!(bobs.len(), 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_first_party_client_skips_consent(pool: PgPool) {
    let env = env(pool).await;
    let application = application(&env, "first_party").await;
    admit_everyone(&env, application).await;
    let alice = member(&env.pool, "alice").await;
    let token = sign_in(&env, alice).await;
    let next = begin(&env, params(application, &[]), Some(&token)).await;
    assert_eq!(next.kind, NextKind::Client);
    assert!(query(&next.location, "code").is_some());
}

#[sqlx::test(migrations = "../../migrations")]
async fn prompt_none_without_a_session_fails_at_the_client(pool: PgPool) {
    let env = env(pool).await;
    let application = application(&env, "explicit").await;
    let next = begin(&env, params(application, &[("prompt", "none")]), None).await;
    assert_eq!(next.kind, NextKind::Client);
    assert_eq!(
        query(&next.location, "error").as_deref(),
        Some("login_required")
    );
    assert_eq!(query(&next.location, "state").as_deref(), Some("xyz"));
    assert_eq!(
        query(&next.location, "iss").as_deref(),
        Some("http://localhost:8000")
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_redirect_uri_that_does_not_match_stays_on_the_error_page(pool: PgPool) {
    let env = env(pool).await;
    let application = application(&env, "explicit").await;
    let mut params = params(application, &[]);
    params.retain(|(name, _)| name != "redirect_uri");
    params.push((
        "redirect_uri".to_owned(),
        "https://evil.example/cb".to_owned(),
    ));
    let next = begin(&env, params, None).await;
    assert_eq!(
        next,
        Next {
            kind: NextKind::Error,
            location: "http://localhost:5173/oauth/error?error=invalid_redirect_uri".to_owned(),
        }
    );
}
