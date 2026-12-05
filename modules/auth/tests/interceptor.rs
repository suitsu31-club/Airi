//! The Caller layer on a real gRPC server: what reaches a handler with a
//! session, a service-account secret, or no valid credential.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`, with the stream `IGGY_STREAM`,
//! default `airi`, and the `auth_session` and `membership_*` topics
//! provisioned).

use app_protobuf::membership::api as pb;
use app_protobuf::membership::api::member_service_client::MemberServiceClient;
use app_protobuf::membership::api::member_service_server::MemberServiceServer;
use auth::config::PolicyConfig;
use auth::rpc::interceptor::AuthLayer;
use auth::services::authenticate::Authenticator;
use auth::services::secret::{CreateSecret, RevokeSecret, ServiceAccountSecretService};
use auth::services::session::{CreateSession, SessionService};
use auth::utils::name::VALID_CREDENTIAL_NAME;
use base::entities::redis::RedisDb;
use base::services::config::{ConfigLoader, ConfigUpdater, UpdateConfig};
use kanau::processor::Processor;
use membership::entities::db::service_account::ServiceAccountId;
use membership::permissions::WriteMembers;
use membership::rpc::api::MemberRpc;
use membership::services::access::{Allowed, MemberObject, ServiceAccountObject};
use membership::services::authz_cache::membership_db;
use membership::services::member::{MemberId, MemberService, SuspendMember};
use membership::services::resolver::PermissionResolver;
use rebac::{Access, Action, AuthMethod, Caller, Object, Scope, Subject};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::SystemTime;
use tonic::transport::server::TcpIncoming;
use tonic::transport::{Channel, Server};
use tonic::{Code, Request};
use uuid::Uuid;
use wakuwaku::deps::iggy::prelude::{Client, IggyClient};
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::{CheckOrder, Predicate, Proven, prove};

const ROOT_ROLE: &str = "00000000-0000-7000-8000-000000000001";
const IDENTITY_ADMIN_ROLE: &str = "00000000-0000-7000-8000-000000000002";
const GROUP_MAINTAINER_ROLE: &str = "00000000-0000-7000-8000-000000000003";

struct Env {
    pool: PgPool,
    resolver: PermissionResolver,
    members: MemberService,
    sessions: SessionService,
    secrets: ServiceAccountSecretService,
    updater: ConfigUpdater,
    client: MemberServiceClient<Channel>,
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
    let resolver = PermissionResolver::new(Db::new(PgSource::new(pool.clone())), redis.clone());
    let config = ConfigLoader::new(Db::new(PgSource::new(pool.clone())), redis.clone());
    let members = MemberService::new(
        membership_db(Db::new(PgSource::new(pool.clone())), redis.clone()),
        publisher.clone(),
        config.clone(),
    );
    let sessions = SessionService::new(
        Db::new(PgSource::new(pool.clone())),
        redis.clone(),
        publisher.clone(),
        config.clone(),
    );
    let secrets = ServiceAccountSecretService::new(
        Db::new(PgSource::new(pool.clone())),
        redis.clone(),
        publisher,
    );
    let authenticator =
        Authenticator::new(sessions.clone(), secrets.clone(), resolver.clone(), config);
    seed_permissions(&pool).await;

    let incoming = TcpIncoming::bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = incoming.local_addr().unwrap();
    let server = Server::builder()
        .layer(AuthLayer::required(authenticator))
        .add_service(MemberServiceServer::new(MemberRpc::new(
            members.clone(),
            resolver.clone(),
        )))
        .serve_with_incoming(incoming);
    tokio::spawn(server);
    let client = MemberServiceClient::connect(format!("http://{addr}"))
        .await
        .unwrap();

    Env {
        updater: ConfigUpdater::new(Db::new(PgSource::new(pool.clone())), redis),
        pool,
        resolver,
        members,
        sessions,
        secrets,
        client,
    }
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

/// An active service account named `username`.
async fn seed_account(pool: &PgPool, username: &str) -> ServiceAccountId {
    let id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO "membership"."subject" ("id", "kind") VALUES ($1, 'service_account')"#,
    )
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."service_account" ("id", "state", "username", "display_name")
           VALUES ($1, 'active', $2, $2)"#,
    )
    .bind(id)
    .bind(username)
    .execute(pool)
    .await
    .unwrap();
    ServiceAccountId(id)
}

/// Grant the built-in organization role `role` to the subject.
async fn grant(pool: &PgPool, subject: Subject, role: &str) {
    let kind = match subject {
        Subject::Member(_) => "member",
        Subject::ServiceAccount(_) => "service_account",
    };
    sqlx::query(
        r#"INSERT INTO "membership"."organization_role_grant"
               ("id", "role_id", "role_kind", "subject_id", "subject_kind")
           SELECT $1, "id", "kind", $3, $4 FROM "membership"."role" WHERE "id" = $2::uuid"#,
    )
    .bind(Uuid::now_v7())
    .bind(role)
    .bind(subject.id())
    .bind(kind)
    .execute(pool)
    .await
    .unwrap();
}

/// Prove `P` for the member acting on `object`, as a handler does.
#[allow(clippy::disallowed_methods)]
async fn guard<O, P>(env: &Env, member: MemberId, object: O) -> Proven<Action<O>, P>
where
    O: Object,
    P: Predicate<Action<O>, Ctx = PermissionResolver>,
{
    let caller = Caller::new(
        Subject::Member(member.0),
        Uuid::now_v7(),
        SystemTime::now(),
        vec![AuthMethod::Passkey],
    );
    prove::<_, P>(
        Action::new(caller, object),
        &env.resolver,
        CheckOrder::Sequential,
    )
    .await
    .unwrap()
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

/// `message` with `authorization: <value>`.
fn with_authorization<T>(message: T, value: &str) -> Request<T> {
    let mut request = Request::new(message);
    request
        .metadata_mut()
        .insert("authorization", value.parse().unwrap());
    request
}

/// `GetSelf` with `authorization: Bearer <token>`.
async fn get_self(env: &mut Env, token: &str) -> Result<pb::Member, tonic::Status> {
    env.client
        .get_self(with_authorization(
            pb::GetSelfRequest {},
            &format!("Bearer {token}"),
        ))
        .await
        .map(tonic::Response::into_inner)
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_call_without_a_valid_credential_is_unauthenticated(pool: PgPool) {
    let mut env = env(pool).await;
    let none = env
        .client
        .get_self(Request::new(pb::GetSelfRequest {}))
        .await
        .unwrap_err();
    assert_eq!(none.code(), Code::Unauthenticated);
    let unknown = get_self(&mut env, "ses_unknown").await.unwrap_err();
    assert_eq!(unknown.code(), Code::Unauthenticated);
    let basic = env
        .client
        .get_self(with_authorization(pb::GetSelfRequest {}, "Basic x"))
        .await
        .unwrap_err();
    assert_eq!(basic.code(), Code::Unauthenticated);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_session_reaches_the_handler_as_its_member(pool: PgPool) {
    let mut env = env(pool).await;
    let member = seed_member(&env.pool, "alice").await;
    let token = sign_in(&env, member).await;
    let me = get_self(&mut env, &token).await.unwrap();
    assert_eq!(me.id, member.0.to_string());
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_caller_without_the_permission_is_denied(pool: PgPool) {
    let mut env = env(pool).await;
    let member = seed_member(&env.pool, "alice").await;
    let other = seed_member(&env.pool, "bob").await;
    let token = sign_in(&env, member).await;
    let status = env
        .client
        .get_member(with_authorization(
            pb::GetMemberRequest {
                member_id: other.0.to_string(),
            },
            &format!("Bearer {token}"),
        ))
        .await
        .unwrap_err();
    assert_eq!(status.code(), Code::PermissionDenied);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_suspended_members_session_is_unauthenticated(pool: PgPool) {
    let mut env = env(pool).await;
    let member = seed_member(&env.pool, "alice").await;
    let admin = seed_member(&env.pool, "admin").await;
    grant(&env.pool, Subject::Member(admin.0), IDENTITY_ADMIN_ROLE).await;
    let token = sign_in(&env, member).await;
    get_self(&mut env, &token).await.unwrap();

    // The hook that deletes the sessions does not run here: the layer
    // rejects the session because its member is no longer active.
    env.members
        .process(SuspendMember {
            guard: guard::<_, Allowed<WriteMembers, MemberObject>>(
                &env,
                admin,
                MemberObject(member),
            )
            .await,
        })
        .await
        .unwrap();
    let status = get_self(&mut env, &token).await.unwrap_err();
    assert_eq!(status.code(), Code::Unauthenticated);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_service_account_secret_authenticates_its_account(pool: PgPool) {
    let mut env = env(pool).await;
    let admin = seed_member(&env.pool, "admin").await;
    grant(&env.pool, Subject::Member(admin.0), IDENTITY_ADMIN_ROLE).await;
    let account = seed_account(&env.pool, "ci-bot").await;
    grant(
        &env.pool,
        Subject::ServiceAccount(account.0),
        IDENTITY_ADMIN_ROLE,
    )
    .await;
    let issued = env
        .secrets
        .process(CreateSecret {
            guard: guard(&env, admin, ServiceAccountObject(account)).await,
            name: VALID_CREDENTIAL_NAME.prove("ci".to_owned()).unwrap(),
            expires_at: None,
        })
        .await
        .unwrap();
    let bearer = format!("Bearer {}", issued.value);

    let listed = env
        .client
        .list_members(with_authorization(
            pb::ListMembersRequest::default(),
            &bearer,
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(listed.members.len(), 1);

    env.secrets
        .process(RevokeSecret {
            guard: guard(&env, admin, ServiceAccountObject(account)).await,
            secret: issued.secret.id,
        })
        .await
        .unwrap();
    let status = env
        .client
        .list_members(with_authorization(
            pb::ListMembersRequest::default(),
            &bearer,
        ))
        .await
        .unwrap_err();
    assert_eq!(status.code(), Code::Unauthenticated);
}

/// The only test with a root holder: `@auth/policy` is cached in Redis,
/// which every test database shares.
#[sqlx::test(migrations = "../../migrations")]
async fn a_root_holder_is_rejected_while_root_sign_in_is_forbidden(pool: PgPool) {
    let mut env = env(pool).await;
    env.updater
        .process(UpdateConfig {
            value: PolicyConfig::default(),
            by: None,
        })
        .await
        .unwrap();
    let root = seed_member(&env.pool, "root").await;
    grant(&env.pool, Subject::Member(root.0), ROOT_ROLE).await;
    let token = sign_in(&env, root).await;
    get_self(&mut env, &token).await.unwrap();

    env.updater
        .process(UpdateConfig {
            value: PolicyConfig {
                permit_root_sign_in: false,
                ..PolicyConfig::default()
            },
            by: None,
        })
        .await
        .unwrap();
    let forbidden = get_self(&mut env, &token).await;

    env.updater
        .process(UpdateConfig {
            value: PolicyConfig::default(),
            by: None,
        })
        .await
        .unwrap();
    assert_eq!(forbidden.unwrap_err().code(), Code::Unauthenticated);
}
