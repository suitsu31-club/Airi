//! The token, revocation and introspection endpoints end to end: codes,
//! refresh rotation and reuse, the session binding, client authentication,
//! service accounts, and consent revocation.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`, with the stream `IGGY_STREAM`,
//! default `airi`, and the topics provisioned). The configuration keeps its
//! defaults: Redis is shared by every test database.

use auth::events::session::RevocationReason;
use auth::services::authenticate::Authenticator;
use auth::services::secret::ServiceAccountSecretService;
use auth::services::session::{CreateSession, EndMemberSessions, SessionService};
use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use connection::entities::db::application::ApplicationId;
use connection::entities::redis::authorization::CodeState;
use connection::services::application_resource;
use connection::services::authorization_code::{AuthorizationCodeService, IssueCode};
use connection::services::claims::{ClaimsService, NoExtraClaims};
use connection::services::client_secret::ClientSecretService;
use connection::services::portal::{OwnGuard, PortalService, RevokeConsent};
use connection::services::signing_key::{PublishedSigningKeys, SigningKeyService};
use connection::services::token::{
    ExchangeToken, IntrospectToken, Introspection, IssuedTokens, RevokeToken, TokenError,
    TokenService,
};
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::permissions::WriteAccessRules;
use membership::services::access::{MemberObject, OwnerOr, ResourceObject};
use membership::services::access_rule::{
    AccessRuleService, CreateAccessRule, ResourceAccessService, SetAccessRule,
};
use membership::services::authz_cache::membership_db;
use membership::services::permission_sync::{PermissionSyncService, SyncPermissions};
use membership::services::query::MembershipQueryService;
use membership::services::resolver::PermissionResolver;
use rebac::{Action, AuthMethod, Caller, IsSelf, Subject};
use serde_json::Value;
use sqlx::PgPool;
use std::fmt::Debug;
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

struct Env {
    pool: PgPool,
    resolver: PermissionResolver,
    sessions: SessionService,
    access: ResourceAccessService,
    rules: AccessRuleService,
    codes: AuthorizationCodeService,
    keys: SigningKeyService,
    tokens: TokenService,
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
    Env {
        tokens: TokenService::new(
            pg(),
            config,
            ClientSecretService::new(pg(), publisher.clone()),
            codes.clone(),
            keys.clone(),
            authenticator,
            sessions.clone(),
            access.clone(),
            ClaimsService::new(
                MembershipQueryService::new(Db::<PgSource, ReadOnly>::new(PgSource::new(
                    pool.clone(),
                ))),
                Arc::new(NoExtraClaims),
            ),
        ),
        portal: PortalService::new(pg(), access.clone(), publisher),
        rules: AccessRuleService::new(db),
        codes,
        keys,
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

/// A client of type `client_type` allowed `openid`, `profile` and
/// `offline_access`, whose access rule (owned by nobody) admits nobody yet.
async fn application(env: &Env, client_type: &str, consent_policy: &str) -> ApplicationId {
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
           VALUES ($1, $2, ARRAY[$3], ARRAY['openid', 'profile', 'offline_access'],
                   3600, 3600, 2592000, $4)"#,
    )
    .bind(id.0)
    .bind(client_type)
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

/// A confidential client that admits every member, and its secret.
async fn confidential(env: &Env) -> (ApplicationId, String) {
    let application = application(env, "confidential", "first_party").await;
    admit_everyone(env, application).await;
    let secret = connection::utils::token::generate(connection::utils::token::CLIENT_SECRET_PREFIX);
    sqlx::query(
        r#"INSERT INTO "connection"."oidc_client_secret"
               ("id", "application_id", "secret_hash", "created_at")
           VALUES ($1, $2, $3, now() AT TIME ZONE 'UTC')"#,
    )
    .bind(Uuid::now_v7())
    .bind(application.0)
    .bind(connection::utils::token::hash(&secret).0.to_vec())
    .execute(&env.pool)
    .await
    .unwrap();
    (application, secret)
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
            everyone: true,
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

/// A code for `member`'s `session` to `application` with `scopes`.
async fn code(
    env: &Env,
    application: ApplicationId,
    member: MemberId,
    session: Uuid,
    scopes: &[&str],
) -> String {
    code_with(env, application, member, session, scopes, Some(CHALLENGE)).await
}

/// As [`code`], for a request that carried `challenge`.
async fn code_with(
    env: &Env,
    application: ApplicationId,
    member: MemberId,
    session: Uuid,
    scopes: &[&str],
    challenge: Option<&str>,
) -> String {
    env.codes
        .process(IssueCode {
            grant: CodeState {
                grant_id: Uuid::now_v7(),
                application_id: application.0,
                redirect_uri: REDIRECT_URI.to_owned(),
                code_challenge: challenge.map(str::to_owned),
                scopes: scopes.iter().map(|s| (*s).to_owned()).collect(),
                nonce: Some("n-0S6_WzA2Mj".to_owned()),
                member_id: member.0,
                session_id: session,
                auth_time_unix_ms: 1_764_000_000_000,
                auth_methods: vec!["passkey".to_owned()],
            },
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

fn basic(application: ApplicationId, secret: &str) -> Option<String> {
    Some(format!(
        "Basic {}",
        STANDARD.encode(format!("{}:{secret}", application.0))
    ))
}

async fn exchange(
    env: &Env,
    pairs: &[(&str, &str)],
    authorization: Option<String>,
) -> Result<IssuedTokens, TokenError> {
    env.tokens
        .process(ExchangeToken {
            params: form(pairs),
            authorization,
        })
        .await
}

/// Redeem `code` as the public client `application`.
async fn redeem(
    env: &Env,
    application: ApplicationId,
    code: &str,
) -> Result<IssuedTokens, TokenError> {
    let client_id = application.0.to_string();
    exchange(
        env,
        &[
            ("grant_type", "authorization_code"),
            ("client_id", &client_id),
            ("code", code),
            ("redirect_uri", REDIRECT_URI),
            ("code_verifier", VERIFIER),
        ],
        None,
    )
    .await
}

/// Refresh with `refresh_token` as the public client `application`.
async fn refresh(
    env: &Env,
    application: ApplicationId,
    refresh_token: &str,
) -> Result<IssuedTokens, TokenError> {
    let client_id = application.0.to_string();
    exchange(
        env,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", &client_id),
            ("refresh_token", refresh_token),
        ],
        None,
    )
    .await
}

async fn introspect(
    env: &Env,
    application: ApplicationId,
    secret: &str,
    token: &str,
) -> Introspection {
    env.tokens
        .process(IntrospectToken {
            params: form(&[("token", token)]),
            authorization: basic(application, secret),
        })
        .await
        .unwrap()
}

async fn revoke(
    env: &Env,
    application: ApplicationId,
    secret: &str,
    token: &str,
) -> Result<(), TokenError> {
    env.tokens
        .process(RevokeToken {
            params: form(&[("token", token), ("token_type_hint", "access_token")]),
            authorization: basic(application, secret),
        })
        .await
}

/// The `error` code a failed request answers with.
fn error_code<T: Debug>(result: Result<T, TokenError>) -> &'static str {
    result.unwrap_err().code()
}

/// Part `index` of the compact JWS `jwt`, as JSON.
fn jwt_part(jwt: &str, index: usize) -> Value {
    let part = jwt.split('.').nth(index).unwrap();
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(part).unwrap()).unwrap()
}

/// A public, first-party client that admits every member, a member and a
/// session of it.
async fn signed_in_member(env: &Env) -> (ApplicationId, MemberId, Uuid) {
    let application = application(env, "public", "first_party").await;
    admit_everyone(env, application).await;
    let alice = member(&env.pool, "alice").await;
    let session = sign_in(env, alice).await;
    (application, alice, session)
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_public_client_exchanges_a_code_for_an_id_token(pool: PgPool) {
    let env = env(pool).await;
    let (application, alice, session) = signed_in_member(&env).await;
    let code = code(&env, application, alice, session, &["openid"]).await;
    let issued = redeem(&env, application, &code).await.unwrap();
    assert!(issued.access_token.starts_with("act_"));
    assert_eq!(issued.expires_in, 3600);
    assert_eq!(issued.scopes, ["openid"]);
    assert!(issued.refresh_token.is_none());

    let id_token = issued.id_token.unwrap();
    let claims = jwt_part(&id_token, 1);
    assert_eq!(claims["iss"], "http://localhost:8000");
    assert_eq!(claims["sub"], alice.0.to_string());
    assert_eq!(claims["aud"], application.0.to_string());
    assert_eq!(claims["nonce"], "n-0S6_WzA2Mj");
    assert_eq!(claims["auth_time"], 1_764_000_000);
    assert_eq!(claims["amr"], serde_json::json!(["hwk"]));
    assert_eq!(
        claims["exp"].as_i64().unwrap() - claims["iat"].as_i64().unwrap(),
        3600
    );
    let published = env.keys.process(PublishedSigningKeys).await.unwrap();
    assert_eq!(jwt_part(&id_token, 0)["kid"], published[0].kid);
}

#[sqlx::test(migrations = "../../migrations")]
async fn refresh_tokens_rotate_and_a_reused_one_revokes_the_grant(pool: PgPool) {
    let env = env(pool).await;
    let (application, alice, session) = signed_in_member(&env).await;
    let code = code(
        &env,
        application,
        alice,
        session,
        &["offline_access", "openid"],
    )
    .await;
    let first = redeem(&env, application, &code)
        .await
        .unwrap()
        .refresh_token
        .unwrap();
    assert!(first.starts_with("rft_"));

    let second = refresh(&env, application, &first).await.unwrap();
    assert!(second.id_token.is_some());
    let second = second.refresh_token.unwrap();
    assert!(second.starts_with("rft_"));
    assert_ne!(second, first);

    assert_eq!(
        error_code(refresh(&env, application, &first).await),
        "invalid_grant"
    );
    assert_eq!(
        error_code(refresh(&env, application, &second).await),
        "invalid_grant"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_refresh_may_narrow_the_scopes_only(pool: PgPool) {
    let env = env(pool).await;
    let (application, alice, session) = signed_in_member(&env).await;
    let code = code(
        &env,
        application,
        alice,
        session,
        &["offline_access", "openid"],
    )
    .await;
    let token = redeem(&env, application, &code)
        .await
        .unwrap()
        .refresh_token
        .unwrap();
    let client_id = application.0.to_string();
    let widened = exchange(
        &env,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", &client_id),
            ("refresh_token", &token),
            ("scope", "openid profile"),
        ],
        None,
    )
    .await;
    assert_eq!(error_code(widened), "invalid_scope");
    let narrowed = exchange(
        &env,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", &client_id),
            ("refresh_token", &token),
            ("scope", "offline_access"),
        ],
        None,
    )
    .await
    .unwrap();
    assert_eq!(narrowed.scopes, ["offline_access"]);
    assert!(narrowed.id_token.is_none());
}

#[sqlx::test(migrations = "../../migrations")]
async fn ending_the_session_ends_its_tokens(pool: PgPool) {
    let env = env(pool).await;
    let (application, alice, session) = signed_in_member(&env).await;
    let code = code(
        &env,
        application,
        alice,
        session,
        &["offline_access", "openid"],
    )
    .await;
    let token = redeem(&env, application, &code)
        .await
        .unwrap()
        .refresh_token
        .unwrap();
    env.sessions
        .process(EndMemberSessions {
            member: alice,
            except: None,
            reason: RevocationReason::ByAdministrator,
            actor: None,
        })
        .await
        .unwrap();
    assert_eq!(
        error_code(refresh(&env, application, &token).await),
        "invalid_grant"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_reused_code_revokes_the_tokens_it_issued(pool: PgPool) {
    let env = env(pool).await;
    let (application, alice, session) = signed_in_member(&env).await;
    let code = code(
        &env,
        application,
        alice,
        session,
        &["offline_access", "openid"],
    )
    .await;
    let token = redeem(&env, application, &code)
        .await
        .unwrap()
        .refresh_token
        .unwrap();
    assert_eq!(
        error_code(redeem(&env, application, &code).await),
        "invalid_grant"
    );
    assert_eq!(
        error_code(refresh(&env, application, &token).await),
        "invalid_grant"
    );
}

/// Redeem `code` with the extra parameters `extra` and the `Authorization`
/// header `authorization`.
async fn redeem_with(
    env: &Env,
    code: &str,
    extra: &[(&str, &str)],
    authorization: Option<String>,
) -> Result<IssuedTokens, TokenError> {
    let mut pairs = vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", REDIRECT_URI),
        ("code_verifier", VERIFIER),
    ];
    pairs.extend_from_slice(extra);
    exchange(env, &pairs, authorization).await
}

#[sqlx::test(migrations = "../../migrations")]
async fn clients_authenticate_as_their_type_requires(pool: PgPool) {
    let env = env(pool).await;
    let (application, secret) = confidential(&env).await;
    let alice = member(&env.pool, "alice").await;
    let session = sign_in(&env, alice).await;
    let client_id = application.0.to_string();
    let scopes = ["openid"];

    let first = code(&env, application, alice, session, &scopes).await;
    redeem_with(&env, &first, &[], basic(application, &secret))
        .await
        .unwrap();
    let second = code(&env, application, alice, session, &scopes).await;
    let post = [
        ("client_id", client_id.as_str()),
        ("client_secret", &secret),
    ];
    redeem_with(&env, &second, &post, None).await.unwrap();
    let third = code(&env, application, alice, session, &scopes).await;
    let wrong = redeem_with(&env, &third, &[], basic(application, "cs_wrong")).await;
    assert!(matches!(
        wrong,
        Err(TokenError::InvalidClient { basic: true })
    ));
    let fourth = code(&env, application, alice, session, &scopes).await;
    let without = redeem_with(&env, &fourth, &[("client_id", &client_id)], None).await;
    assert_eq!(error_code(without), "invalid_client");

    let public = application_with_member(&env, "public").await;
    let code = code(&env, public, alice, session, &scopes).await;
    let public_id = public.0.to_string();
    let with_secret = redeem_with(
        &env,
        &code,
        &[("client_id", &public_id), ("client_secret", "cs_x")],
        None,
    )
    .await;
    assert_eq!(error_code(with_secret), "invalid_client");
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_exempt_client_exchanges_without_a_verifier(pool: PgPool) {
    let env = env(pool).await;
    let (application, secret) = confidential(&env).await;
    let alice = member(&env.pool, "alice").await;
    let session = sign_in(&env, alice).await;
    let scopes = ["openid"];
    let without_verifier = async |code: &str| {
        exchange(
            &env,
            &[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", REDIRECT_URI),
            ],
            basic(application, &secret),
        )
        .await
    };

    // Not exempt yet: the verifier is required.
    let bare = code_with(&env, application, alice, session, &scopes, None).await;
    assert_eq!(error_code(without_verifier(&bare).await), "invalid_request");

    sqlx::query(
        r#"UPDATE "connection"."oidc_client" SET "require_pkce" = false
           WHERE "application_id" = $1"#,
    )
    .bind(application.0)
    .execute(&env.pool)
    .await
    .unwrap();
    // The refused request did not spend the code.
    let issued = without_verifier(&bare).await.unwrap();
    assert!(issued.id_token.is_some());

    // A code issued with a challenge still needs its verifier.
    let held = code(&env, application, alice, session, &scopes).await;
    assert_eq!(error_code(without_verifier(&held).await), "invalid_grant");
}

/// A first-party client of `client_type` that admits every member.
async fn application_with_member(env: &Env, client_type: &str) -> ApplicationId {
    let application = application(env, client_type, "first_party").await;
    admit_everyone(env, application).await;
    application
}

/// Redeem a code of `member`'s `session` with `scopes` as the confidential
/// client `application`.
async fn redeem_confidential(
    env: &Env,
    (application, secret): (ApplicationId, &str),
    member: MemberId,
    session: Uuid,
    scopes: &[&str],
) -> IssuedTokens {
    let code = code(env, application, member, session, scopes).await;
    exchange(
        env,
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", REDIRECT_URI),
            ("code_verifier", VERIFIER),
        ],
        basic(application, secret),
    )
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_the_audience_introspects_a_token(pool: PgPool) {
    let env = env(pool).await;
    let (a, a_secret) = confidential(&env).await;
    let (b, b_secret) = confidential(&env).await;
    let alice = member(&env.pool, "alice").await;
    let session = sign_in(&env, alice).await;
    let issued = redeem_confidential(
        &env,
        (a, &a_secret),
        alice,
        session,
        &["offline_access", "openid"],
    )
    .await;

    let Introspection::Active(active) = introspect(&env, a, &a_secret, &issued.access_token).await
    else {
        panic!("the audience sees the token inactive");
    };
    assert_eq!(active.subject, alice.0);
    assert_eq!(active.client_id, a.0);
    assert_eq!(active.audience, a);
    assert_eq!(active.scopes, ["offline_access", "openid"]);
    assert_eq!(active.expires_at - active.issued_at, 3600);
    assert_eq!(
        introspect(&env, b, &b_secret, &issued.access_token).await,
        Introspection::Inactive
    );

    revoke(&env, a, &a_secret, &issued.access_token)
        .await
        .unwrap();
    assert_eq!(
        introspect(&env, a, &a_secret, &issued.access_token).await,
        Introspection::Inactive
    );
    let refreshed = exchange(
        &env,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", &issued.refresh_token.unwrap()),
        ],
        basic(a, &a_secret),
    )
    .await;
    assert!(refreshed.is_ok(), "{refreshed:?}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn revoking_a_refresh_token_ends_its_grant(pool: PgPool) {
    let env = env(pool).await;
    let (a, a_secret) = confidential(&env).await;
    let (b, b_secret) = confidential(&env).await;
    let alice = member(&env.pool, "alice").await;
    let session = sign_in(&env, alice).await;
    let scopes = ["offline_access", "openid"];
    let issued = redeem_confidential(&env, (a, &a_secret), alice, session, &scopes).await;
    let refresh_token = issued.refresh_token.unwrap();

    assert_eq!(
        error_code(revoke(&env, b, &b_secret, &refresh_token).await),
        "unauthorized_client"
    );
    revoke(&env, a, &a_secret, &refresh_token).await.unwrap();
    let refreshed = exchange(
        &env,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", &refresh_token),
        ],
        basic(a, &a_secret),
    )
    .await;
    assert_eq!(error_code(refreshed), "invalid_grant");
    assert_eq!(
        introspect(&env, a, &a_secret, &issued.access_token).await,
        Introspection::Inactive
    );
    revoke(&env, a, &a_secret, "rft_unknown").await.unwrap();
    revoke(&env, a, &a_secret, "something else").await.unwrap();
}

/// An active service account in a new group, and one of its secrets.
async fn service_account(env: &Env) -> (Uuid, Uuid, String) {
    let id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO "membership"."subject" ("id", "kind") VALUES ($1, 'service_account')"#,
    )
    .bind(id)
    .execute(&env.pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."service_account" ("id", "state", "username", "display_name")
           VALUES ($1, 'active', 'robot', 'Robot')"#,
    )
    .bind(id)
    .execute(&env.pool)
    .await
    .unwrap();
    let secret = format!("svc_{}", Uuid::now_v7().simple());
    sqlx::query(
        r#"INSERT INTO "auth"."service_account_secret"
               ("id", "service_account_id", "name", "secret_hash")
           VALUES ($1, $2, 'ci', $3)"#,
    )
    .bind(Uuid::now_v7())
    .bind(id)
    .bind(auth::utils::token::hash(&secret).0.to_vec())
    .execute(&env.pool)
    .await
    .unwrap();
    let group = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO "membership"."group" ("id", "slug", "name") VALUES ($1, 'bots', 'Bots')"#,
    )
    .bind(group)
    .execute(&env.pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."group_membership" ("group_id", "subject_id") VALUES ($1, $2)"#,
    )
    .bind(group)
    .bind(id)
    .execute(&env.pool)
    .await
    .unwrap();
    (id, group, secret)
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_service_account_gets_a_token_for_a_resource_that_admits_it(pool: PgPool) {
    let env = env(pool).await;
    // Rows written before any access check, so nothing stale is cached.
    let (account, group, secret) = service_account(&env).await;
    let resource = application(&env, "confidential", "first_party").await;
    sqlx::query(
        r#"INSERT INTO "membership"."access_rule_group" ("resource_kind", "resource_id", "group_id")
           VALUES ('connection.application', $1, $2)"#,
    )
    .bind(resource.0)
    .bind(group)
    .execute(&env.pool)
    .await
    .unwrap();
    let resource_secret = connection::utils::token::generate("cs_");
    sqlx::query(
        r#"INSERT INTO "connection"."oidc_client_secret"
               ("id", "application_id", "secret_hash", "created_at")
           VALUES ($1, $2, $3, now() AT TIME ZONE 'UTC')"#,
    )
    .bind(Uuid::now_v7())
    .bind(resource.0)
    .bind(connection::utils::token::hash(&resource_secret).0.to_vec())
    .execute(&env.pool)
    .await
    .unwrap();
    // `everyone` admits members only.
    let elsewhere = application_with_member(&env, "confidential").await;

    let account_id = account.to_string();
    let resource_id = resource.0.to_string();
    let elsewhere_id = elsewhere.0.to_string();
    let request = |extra: &[(&'static str, &'static str)]| {
        let mut pairs = vec![
            ("grant_type".to_owned(), "client_credentials".to_owned()),
            ("client_id".to_owned(), account_id.clone()),
            ("client_secret".to_owned(), secret.clone()),
        ];
        pairs.extend(
            extra
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned())),
        );
        pairs
    };
    let send = |mut pairs: Vec<(String, String)>, resource: Option<&str>| {
        if let Some(resource) = resource {
            pairs.push(("resource".to_owned(), resource.to_owned()));
        }
        env.tokens.process(ExchangeToken {
            params: pairs,
            authorization: None,
        })
    };

    let issued = send(request(&[]), Some(&resource_id)).await.unwrap();
    assert!(issued.access_token.starts_with("act_"));
    assert!(issued.refresh_token.is_none() && issued.id_token.is_none());
    let Introspection::Active(active) =
        introspect(&env, resource, &resource_secret, &issued.access_token).await
    else {
        panic!("the resource sees the token inactive");
    };
    assert_eq!(active.subject, account);
    assert_eq!(active.client_id, account);
    assert!(active.scopes.is_empty());

    assert_eq!(
        error_code(send(request(&[]), Some(&elsewhere_id)).await),
        "invalid_target"
    );
    assert_eq!(error_code(send(request(&[]), None).await), "invalid_target");
    assert_eq!(
        error_code(send(request(&[("scope", "openid")]), Some(&resource_id)).await),
        "invalid_scope"
    );
    let mut wrong = request(&[]);
    wrong[2].1 = "svc_wrong".to_owned();
    assert_eq!(
        error_code(send(wrong, Some(&resource_id)).await),
        "invalid_client"
    );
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

#[sqlx::test(migrations = "../../migrations")]
async fn revoking_consent_ends_the_tokens(pool: PgPool) {
    let env = env(pool).await;
    let application = application(&env, "public", "explicit").await;
    admit_everyone(&env, application).await;
    let alice = member(&env.pool, "alice").await;
    let session = sign_in(&env, alice).await;
    sqlx::query(
        r#"INSERT INTO "connection"."consent" ("member_id", "application_id", "scopes")
           VALUES ($1, $2, ARRAY['offline_access', 'openid'])"#,
    )
    .bind(alice.0)
    .bind(application.0)
    .execute(&env.pool)
    .await
    .unwrap();
    let code = code(
        &env,
        application,
        alice,
        session,
        &["offline_access", "openid"],
    )
    .await;
    let token = redeem(&env, application, &code)
        .await
        .unwrap()
        .refresh_token
        .unwrap();
    env.portal
        .process(RevokeConsent {
            guard: own(&env, alice).await,
            application,
        })
        .await
        .unwrap();
    assert_eq!(
        error_code(refresh(&env, application, &token).await),
        "invalid_grant"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn malformed_requests_are_refused(pool: PgPool) {
    let env = env(pool).await;
    let (application, _, _) = signed_in_member(&env).await;
    let client_id = application.0.to_string();
    assert!(matches!(
        exchange(
            &env,
            &[("grant_type", "password"), ("client_id", &client_id)],
            None
        )
        .await,
        Err(TokenError::UnsupportedGrantType)
    ));
    assert_eq!(
        error_code(exchange(&env, &[("client_id", &client_id)], None).await),
        "invalid_request"
    );
    assert_eq!(
        error_code(
            exchange(
                &env,
                &[
                    ("grant_type", "refresh_token"),
                    ("grant_type", "refresh_token"),
                    ("client_id", &client_id),
                ],
                None,
            )
            .await
        ),
        "invalid_request"
    );
    assert_eq!(
        error_code(
            exchange(
                &env,
                &[
                    ("grant_type", "authorization_code"),
                    ("client_id", &client_id),
                    ("code", "azc_unknown"),
                    ("redirect_uri", REDIRECT_URI),
                    ("code_verifier", VERIFIER),
                ],
                None,
            )
            .await
        ),
        "invalid_grant"
    );
}
