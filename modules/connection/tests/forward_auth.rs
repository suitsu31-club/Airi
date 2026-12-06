//! Forward-auth end to end: the handshake from a protected host through the
//! forward-auth page and back, the grant it leaves on the host, and what
//! ends a grant.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`, with the stream `IGGY_STREAM`,
//! default `airi`, and the topics provisioned). The configuration keeps its
//! defaults: Redis is shared by every test database.

use auth::services::session::{CreateSession, EndCallerSession, SessionService};
use base::Error;
use base::config::SiteMetadataConfig;
use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use connection::entities::db::application::ApplicationId;
use connection::entities::redis::forward_auth::{DECISIONS, ProxyIdentity};
use connection::services::application_resource;
use connection::services::forward_auth::{
    BeginForwardAuth, ForwardAuthService, Step, StepKind, Verdict, Verify,
};
use connection::utils::token;
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::services::access_rule::{
    CreateAccessRule, DeleteAccessRule, ResourceAccessService,
};
use membership::services::authz_cache::membership_db;
use membership::services::query::MembershipQueryService;
use membership::services::resolver::PermissionResolver;
use rebac::{AuthMethod, Caller, Subject};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::SystemTime;
use uuid::Uuid;
use wakuwaku::deps::iggy::prelude::{Client, IggyClient};
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadOnly, ReadWrite};
use wakuwaku::iggy::Publisher;

const HOST: &str = "app.localhost:8080";
const TARGET: &str = "http://app.localhost:8080/dashboard?tab=1";

struct Env {
    pool: PgPool,
    redis: RedisDb<ReadWrite>,
    sessions: SessionService,
    access: ResourceAccessService,
    forward_auth: ForwardAuthService,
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
    let read_only = || Db::<PgSource, ReadOnly>::new(PgSource::new(pool.clone()));
    let resolver = PermissionResolver::new(read_only(), redis.clone());
    let db = membership_db(Db::new(PgSource::new(pool.clone())), redis.clone());
    let config = ConfigLoader::new(read_only(), redis.clone());
    let sessions = SessionService::new(
        Db::new(PgSource::new(pool.clone())),
        redis.clone(),
        publisher,
        config.clone(),
    );
    let access = ResourceAccessService::new(db, resolver);
    Env {
        forward_auth: ForwardAuthService::new(
            read_only(),
            redis.clone(),
            config,
            sessions.clone(),
            access.clone(),
            MembershipQueryService::new(read_only()),
        ),
        pool,
        redis,
        sessions,
        access,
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

/// A proxy application protecting `host`, whose access rule admits only
/// its owner `owner`.
async fn application(env: &Env, host: &str, owner: MemberId) -> ApplicationId {
    let id = ApplicationId(Uuid::now_v7());
    sqlx::query(
        r#"INSERT INTO "connection"."application" ("id", "name", "protocol")
           VALUES ($1, 'Grafana', 'proxy')"#,
    )
    .bind(id.0)
    .execute(&env.pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "connection"."proxy_host" ("host", "application_id") VALUES ($1, $2)"#,
    )
    .bind(host)
    .bind(id.0)
    .execute(&env.pool)
    .await
    .unwrap();
    env.access
        .process(CreateAccessRule {
            resource: application_resource(id),
            owner: Some(Subject::Member(owner.0)),
        })
        .await
        .unwrap();
    id
}

/// A fresh session of `member`, as the edge listener sees its browser.
#[allow(clippy::disallowed_methods)]
async fn sign_in(env: &Env, member: MemberId) -> Caller {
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
    Caller::new(
        Subject::Member(member.0),
        created.session.id,
        SystemTime::now(),
        vec![AuthMethod::Passkey],
    )
}

/// What the proxy asks about `uri` on `host`.
async fn verify(
    env: &Env,
    host: &str,
    uri: &str,
    navigation: bool,
    grant: Option<&str>,
    state: Option<&str>,
) -> Verdict {
    env.forward_auth
        .process(Verify {
            proto: "http".to_owned(),
            host: host.to_owned(),
            uri: uri.to_owned(),
            navigation,
            grant: grant.map(str::to_owned),
            state: state.map(str::to_owned),
        })
        .await
        .unwrap()
}

async fn begin(env: &Env, rd: &str, state: &str, caller: Option<Caller>) -> Result<Step, Error> {
    env.forward_auth
        .process(BeginForwardAuth {
            rd: rd.to_owned(),
            state: state.to_owned(),
            caller,
        })
        .await
}

/// The path and query of the callback `location`, as the proxy forwards it.
fn callback_uri(location: &str) -> &str {
    location.strip_prefix(&format!("http://{HOST}")).unwrap()
}

/// The handshake state of a navigation to [`TARGET`] without a grant.
async fn handshake(env: &Env) -> String {
    match verify(env, HOST, "/dashboard?tab=1", true, None, None).await {
        Verdict::Handshake { location, state } => {
            let web_origin = SiteMetadataConfig::default().web_origin;
            let query = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("rd", TARGET)
                .append_pair("state", &state)
                .finish();
            assert_eq!(
                location,
                format!("{}/forward-auth?{query}", web_origin.as_str())
            );
            state
        }
        other => panic!("expected a handshake, got {other:?}"),
    }
}

/// A grant for `caller`'s session on [`HOST`], through the whole handshake.
async fn grant(env: &Env, caller: Caller) -> String {
    let state = handshake(env).await;
    let step = begin(env, TARGET, &state, Some(caller)).await.unwrap();
    assert_eq!(step.kind, StepKind::Callback);
    match verify(
        env,
        HOST,
        callback_uri(&step.location),
        true,
        None,
        Some(&state),
    )
    .await
    {
        Verdict::Callback {
            location,
            grant: Some(grant),
        } => {
            assert_eq!(location, TARGET);
            grant
        }
        other => panic!("expected a grant, got {other:?}"),
    }
}

/// Forget the cached decision on `grant`, as its 30 seconds running out
/// would.
async fn expire_decision(env: &Env, grant: &str) {
    env.redis
        .process(DECISIONS.remove(&token::hash(grant)))
        .await
        .unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_member_crosses_the_handshake_and_is_let_through(pool: PgPool) {
    let env = env(pool).await;
    let alice = member(&env.pool, "alice").await;
    application(&env, HOST, alice).await;
    let caller = sign_in(&env, alice).await;

    // Only a navigation is sent through the handshake.
    assert_eq!(
        verify(&env, HOST, "/api", false, None, None).await,
        Verdict::Unauthorized
    );
    let state = handshake(&env).await;

    // Signed out, the page sends the browser to sign in and back.
    let step = begin(&env, TARGET, &state, None).await.unwrap();
    assert_eq!(step.kind, StepKind::SignIn);
    let return_to = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("rd", TARGET)
        .append_pair("state", &state)
        .finish();
    let sign_in_page = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("return_to", &format!("/forward-auth?{return_to}"))
        .finish();
    assert!(step.location.ends_with(&format!("/sign-in?{sign_in_page}")));

    let grant = grant(&env, caller).await;
    for (navigation, uri) in [(true, "/"), (false, "/api/x")] {
        assert_eq!(
            verify(&env, HOST, uri, navigation, Some(&grant), None).await,
            Verdict::Allow(ProxyIdentity {
                member_id: alice.0,
                username: Some("alice".to_owned()),
                name: Some("alice".to_owned()),
                email: None,
                groups: Vec::new(),
            })
        );
        expire_decision(&env, &grant).await;
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_code_goes_only_to_the_browser_that_began_and_only_once(pool: PgPool) {
    let env = env(pool).await;
    let alice = member(&env.pool, "alice").await;
    application(&env, HOST, alice).await;
    let caller = sign_in(&env, alice).await;

    // Another browser's state (or none) gets no grant, and starts over.
    let state = handshake(&env).await;
    let step = begin(&env, TARGET, &state, Some(caller.clone()))
        .await
        .unwrap();
    let other = handshake(&env).await;
    let uri = callback_uri(&step.location).to_owned();
    assert_eq!(
        verify(&env, HOST, &uri, true, None, Some(&other)).await,
        Verdict::Callback {
            location: TARGET.to_owned(),
            grant: None
        }
    );
    // The code is spent even so.
    assert_eq!(
        verify(&env, HOST, &uri, true, None, Some(&state)).await,
        Verdict::Callback {
            location: format!("http://{HOST}/"),
            grant: None
        }
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_access_rule_decides_who_crosses(pool: PgPool) {
    let env = env(pool).await;
    let alice = member(&env.pool, "alice").await;
    let bob = member(&env.pool, "bob").await;
    let id = application(&env, HOST, alice).await;

    let state = handshake(&env).await;
    let step = begin(&env, TARGET, &state, Some(sign_in(&env, bob).await))
        .await
        .unwrap();
    assert_eq!(step.kind, StepKind::AccessDenied);
    assert!(
        step.location
            .ends_with("/forward-auth/denied?host=app.localhost%3A8080")
    );

    // A grant stops working once the rule refuses its member.
    let grant = grant(&env, sign_in(&env, alice).await).await;
    env.access
        .process(DeleteAccessRule {
            resource: application_resource(id),
        })
        .await
        .unwrap();
    expire_decision(&env, &grant).await;
    assert_eq!(
        verify(&env, HOST, "/api", false, Some(&grant), None).await,
        Verdict::Forbidden
    );
    assert!(matches!(
        verify(&env, HOST, "/", true, Some(&grant), None).await,
        Verdict::Handshake { .. }
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_grant_holds_on_its_host_while_its_session_lives(pool: PgPool) {
    let env = env(pool).await;
    let alice = member(&env.pool, "alice").await;
    application(&env, HOST, alice).await;
    let other_host = "other.localhost:8080";
    application(&env, other_host, alice).await;
    let caller = sign_in(&env, alice).await;
    let grant = grant(&env, caller.clone()).await;

    // Another protected host does not take it.
    assert_eq!(
        verify(&env, other_host, "/api", false, Some(&grant), None).await,
        Verdict::Unauthorized
    );
    // A host no application protects is refused outright.
    assert_eq!(
        verify(&env, "nobody.localhost", "/", true, Some(&grant), None).await,
        Verdict::Forbidden
    );

    env.sessions
        .process(EndCallerSession { caller })
        .await
        .unwrap();
    expire_decision(&env, &grant).await;
    assert_eq!(
        verify(&env, HOST, "/api", false, Some(&grant), None).await,
        Verdict::Unauthorized
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_page_refuses_links_it_did_not_make(pool: PgPool) {
    let env = env(pool).await;
    let alice = member(&env.pool, "alice").await;
    application(&env, HOST, alice).await;
    let state = token::generate(token::PROXY_STATE_PREFIX);
    for (rd, state) in [
        ("http://unprotected.localhost/", state.as_str()),
        ("http://app.example.com/", state.as_str()),
        (TARGET, "fws_short"),
    ] {
        assert!(matches!(
            begin(&env, rd, state, None).await,
            Err(Error::InvalidInput)
        ));
    }
}
