//! The userinfo endpoint and the claims of ID tokens end to end: what each
//! scope releases from the directory, the client's claim settings, and the
//! bearer token errors.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`, with the stream `IGGY_STREAM`,
//! default `airi`, and the topics provisioned). The configuration keeps its
//! defaults: Redis is shared by every test database.

use auth::services::authenticate::Authenticator;
use auth::services::secret::ServiceAccountSecretService;
use auth::services::session::{CreateSession, SessionService};
use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use connection::entities::db::application::ApplicationId;
use connection::entities::redis::authorization::CodeState;
use connection::services::application_resource;
use connection::services::authorization_code::{AuthorizationCodeService, IssueCode};
use connection::services::claims::{ClaimsService, NoExtraClaims};
use connection::services::client_secret::ClientSecretService;
use connection::services::signing_key::SigningKeyService;
use connection::services::token::{
    ExchangeToken, GetUserInfo, IssuedTokens, TokenService, UserInfoError,
};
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
use serde_json::{Map, Value, json};
use sqlx::PgPool;
use std::sync::Arc;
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
const ALL_SCOPES: &[&str] = &["email", "groups", "openid", "profile", "roles"];

struct Env {
    pool: PgPool,
    resolver: PermissionResolver,
    sessions: SessionService,
    access: ResourceAccessService,
    rules: AccessRuleService,
    codes: AuthorizationCodeService,
    tokens: TokenService,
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
    let keys = SigningKeyService::new(pg(), redis, config.clone());
    let claims = ClaimsService::new(
        MembershipQueryService::new(Db::<PgSource, ReadOnly>::new(PgSource::new(pool.clone()))),
        Arc::new(NoExtraClaims),
    );
    Env {
        tokens: TokenService::new(
            pg(),
            config,
            ClientSecretService::new(pg(), publisher),
            codes.clone(),
            keys,
            authenticator,
            sessions.clone(),
            access.clone(),
            claims,
        ),
        rules: AccessRuleService::new(db),
        codes,
        access,
        sessions,
        resolver,
        pool,
    }
}

/// An active member named `username`, whose display name is `Alice`.
async fn member(pool: &PgPool, username: &str) -> MemberId {
    let id = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO "membership"."subject" ("id", "kind") VALUES ($1, 'member')"#)
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."member" ("id", "state", "username", "display_name")
           VALUES ($1, 'active', $2, 'Alice')"#,
    )
    .bind(id)
    .bind(username)
    .execute(pool)
    .await
    .unwrap();
    MemberId(id)
}

/// A group `slug` under `parent`.
async fn group(pool: &PgPool, slug: &str, parent: Option<Uuid>) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO "membership"."group" ("id", "slug", "name", "parent_id")
           VALUES ($1, $2, $2, $3)"#,
    )
    .bind(id)
    .bind(slug)
    .bind(parent)
    .execute(pool)
    .await
    .unwrap();
    id
}

/// `member`'s directory: a verified primary address, a membership of `eng`
/// (under `org`), an expired one of `old`, and the organization role
/// `Editor`. Answers the ID of `eng`.
async fn directory(pool: &PgPool, member: MemberId) -> Uuid {
    sqlx::query(
        r#"INSERT INTO "membership"."contact_address"
               ("id", "member_id", "address", "verified", "is_primary")
           VALUES ($1, $2, 'alice@example.com', true, true)"#,
    )
    .bind(Uuid::now_v7())
    .bind(member.0)
    .execute(pool)
    .await
    .unwrap();
    let org = group(pool, "org", None).await;
    let eng = group(pool, "eng", Some(org)).await;
    let old = group(pool, "old", None).await;
    sqlx::query(
        r#"INSERT INTO "membership"."group_membership" ("group_id", "subject_id")
           VALUES ($1, $2)"#,
    )
    .bind(eng)
    .bind(member.0)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."group_membership"
               ("group_id", "subject_id", "valid_from", "valid_until")
           VALUES ($1, $2, (now() AT TIME ZONE 'UTC') - interval '2 days',
                   (now() AT TIME ZONE 'UTC') - interval '1 day')"#,
    )
    .bind(old)
    .bind(member.0)
    .execute(pool)
    .await
    .unwrap();
    let role = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO "membership"."role" ("id", "kind", "scope", "name")
           VALUES ($1, 'custom', 'organization', 'Editor')"#,
    )
    .bind(role)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."organization_role_grant"
               ("id", "role_id", "role_kind", "subject_id", "subject_kind")
           VALUES ($1, $2, 'custom', $3, 'member')"#,
    )
    .bind(Uuid::now_v7())
    .bind(role)
    .bind(member.0)
    .execute(pool)
    .await
    .unwrap();
    eng
}

/// A public, first-party client allowed every scope, whose access rule
/// (owned by nobody) admits nobody yet.
async fn application(env: &Env) -> ApplicationId {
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
           VALUES ($1, 'public', ARRAY[$2],
                   ARRAY['openid', 'profile', 'email', 'groups', 'roles'],
                   3600, 3600, 2592000, 'first_party')"#,
    )
    .bind(id.0)
    .bind(REDIRECT_URI)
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

/// Whether every active member may use `application`, as an identity admin
/// sets it.
async fn admit_everyone(env: &Env, application: ApplicationId, everyone: bool) {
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
            everyone,
            groups: Vec::new(),
            roles: Vec::new(),
        })
        .await
        .unwrap();
}

/// The ID of a fresh session of `member`.
async fn sign_in(env: &Env, member: MemberId) -> Uuid {
    env.sessions
        .process(CreateSession {
            member,
            methods: vec![AuthMethod::Passkey],
            ip: None,
            user_agent: None,
        })
        .await
        .unwrap()
        .session
        .id
}

/// The tokens of a code for `member`'s `session` to `application` with
/// `scopes`.
async fn redeem(
    env: &Env,
    application: ApplicationId,
    member: MemberId,
    session: Uuid,
    scopes: &[&str],
) -> IssuedTokens {
    let code = env
        .codes
        .process(IssueCode {
            grant: CodeState {
                grant_id: Uuid::now_v7(),
                application_id: application.0,
                redirect_uri: REDIRECT_URI.to_owned(),
                code_challenge: Some(CHALLENGE.to_owned()),
                scopes: scopes.iter().map(|s| (*s).to_owned()).collect(),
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

fn form(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

/// The userinfo answer for the bearer token `access_token`.
async fn userinfo(env: &Env, access_token: &str) -> Result<Map<String, Value>, UserInfoError> {
    env.tokens
        .process(GetUserInfo {
            authorization: Some(format!("Bearer {access_token}")),
            params: Vec::new(),
        })
        .await
}

/// The claims of the compact JWS `jwt`.
fn jwt_claims(jwt: &str) -> Value {
    let part = jwt.split('.').nth(1).unwrap();
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(part).unwrap()).unwrap()
}

/// A client that admits every member, and a member with a directory and a
/// session; answers them with the ID of the member's group `eng`.
async fn signed_in_member(env: &Env) -> (ApplicationId, MemberId, Uuid, Uuid) {
    let application = application(env).await;
    admit_everyone(env, application, true).await;
    let alice = member(&env.pool, "alice").await;
    let eng = directory(&env.pool, alice).await;
    let session = sign_in(env, alice).await;
    (application, alice, session, eng)
}

#[sqlx::test(migrations = "../../migrations")]
async fn userinfo_releases_what_the_scopes_grant(pool: PgPool) {
    let env = env(pool).await;
    let (application, alice, session, _) = signed_in_member(&env).await;
    let issued = redeem(&env, application, alice, session, ALL_SCOPES).await;
    let mut claims = userinfo(&env, &issued.access_token).await.unwrap();
    assert!(claims.remove("updated_at").unwrap().is_i64());
    assert_eq!(
        Value::Object(claims),
        json!({
            "sub": alice.0.to_string(),
            "name": "Alice",
            "preferred_username": "alice",
            "email": "alice@example.com",
            "email_verified": true,
            "groups": ["eng", "org"],
            "roles": ["Editor"],
        })
    );

    let openid_only = redeem(&env, application, alice, session, &["openid"]).await;
    assert_eq!(
        Value::Object(userinfo(&env, &openid_only.access_token).await.unwrap()),
        json!({ "sub": alice.0.to_string() })
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_bad_or_missing_token_is_challenged(pool: PgPool) {
    let env = env(pool).await;
    let (application, alice, session, _) = signed_in_member(&env).await;
    let issued = redeem(&env, application, alice, session, &["openid"]).await;

    let missing = env
        .tokens
        .process(GetUserInfo {
            authorization: None,
            params: Vec::new(),
        })
        .await;
    assert!(matches!(missing, Err(UserInfoError::MissingToken)));
    assert!(matches!(
        userinfo(&env, "act_garbage").await,
        Err(UserInfoError::InvalidToken)
    ));
    let twice = env
        .tokens
        .process(GetUserInfo {
            authorization: Some(format!("Bearer {}", issued.access_token)),
            params: form(&[("access_token", &issued.access_token)]),
        })
        .await;
    assert!(matches!(twice, Err(UserInfoError::InvalidRequest(_))));
    let in_form = env
        .tokens
        .process(GetUserInfo {
            authorization: None,
            params: form(&[("access_token", &issued.access_token)]),
        })
        .await;
    assert!(in_form.is_ok());

    let without_openid = redeem(&env, application, alice, session, &["profile"]).await;
    assert!(matches!(
        userinfo(&env, &without_openid.access_token).await,
        Err(UserInfoError::InsufficientScope)
    ));

    admit_everyone(&env, application, false).await;
    assert!(matches!(
        userinfo(&env, &issued.access_token).await,
        Err(UserInfoError::InvalidToken)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_renamed_and_filtered_groups_claim(pool: PgPool) {
    let env = env(pool).await;
    let (application, alice, session, eng) = signed_in_member(&env).await;
    sqlx::query(
        r#"UPDATE "connection"."oidc_client"
           SET "groups_claim" = 'teams', "group_filter" = ARRAY[$2]::uuid[]
           WHERE "application_id" = $1"#,
    )
    .bind(application.0)
    .bind(eng)
    .execute(&env.pool)
    .await
    .unwrap();
    let issued = redeem(&env, application, alice, session, &["groups", "openid"]).await;
    assert_eq!(
        Value::Object(userinfo(&env, &issued.access_token).await.unwrap()),
        json!({ "sub": alice.0.to_string(), "teams": ["eng"] })
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_id_token_names_its_session_and_carries_profile_claims_on_request(pool: PgPool) {
    let env = env(pool).await;
    let (application, alice, session, _) = signed_in_member(&env).await;
    let before = redeem(&env, application, alice, session, ALL_SCOPES).await;
    let claims = jwt_claims(&before.id_token.unwrap());
    assert_eq!(claims["sid"], session.to_string());
    assert!(claims.get("name").is_none());
    assert!(claims.get("email").is_none());

    sqlx::query(
        r#"UPDATE "connection"."oidc_client" SET "profile_in_id_token" = true
           WHERE "application_id" = $1"#,
    )
    .bind(application.0)
    .execute(&env.pool)
    .await
    .unwrap();
    let after = redeem(&env, application, alice, session, ALL_SCOPES).await;
    let claims = jwt_claims(&after.id_token.unwrap());
    assert_eq!(claims["name"], "Alice");
    assert_eq!(claims["preferred_username"], "alice");
    assert!(claims.get("email").is_none());
    assert!(claims.get("groups").is_none());
}
