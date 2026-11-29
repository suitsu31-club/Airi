//! The gRPC edge: a missing caller, a denied caller, a malformed ID, and an
//! identity admin creating and reading a member through `MemberRpc`.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`, with the stream `IGGY_STREAM`,
//! default `airi`, and the `membership_*` topics provisioned).

use app_protobuf::membership::api as pb;
use app_protobuf::membership::api::member_service_server::MemberService as _;
use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use membership::permissions::PERMISSIONS;
use membership::rpc::MemberRpc;
use membership::services::authz_cache::membership_db;
use membership::services::member::MemberService;
use membership::services::resolver::PermissionResolver;
use rebac::{Access, AuthMethod, Caller, Scope, Subject};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::SystemTime;
use tonic::{Code, Request};
use uuid::Uuid;
use wakuwaku::deps::iggy::prelude::{Client, IggyClient};
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::iggy::Publisher;

const IDENTITY_ADMIN_ROLE: &str = "00000000-0000-7000-8000-000000000002";
const GROUP_MAINTAINER_ROLE: &str = "00000000-0000-7000-8000-000000000003";

async fn rpc(pool: &PgPool) -> MemberRpc {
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
    let db = membership_db(Db::new(PgSource::new(pool.clone())), redis);
    seed_permissions(pool).await;
    let members = MemberService::new(db, publisher, resolver.clone(), config);
    MemberRpc::new(members, resolver)
}

/// Every permission of the module, held by the built-in roles as
/// `manage-tool permissions sync` sets them up.
async fn seed_permissions(pool: &PgPool) {
    for spec in PERMISSIONS {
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
async fn seed_member(pool: &PgPool, username: &str) -> Uuid {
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
    id
}

/// Grant the built-in organization role `role` to the member.
async fn grant(pool: &PgPool, member: Uuid, role: &str) {
    sqlx::query(
        r#"INSERT INTO "membership"."organization_role_grant"
               ("id", "role_id", "role_kind", "subject_id", "subject_kind")
           SELECT $1, "id", "kind", $3, 'member' FROM "membership"."role" WHERE "id" = $2::uuid"#,
    )
    .bind(Uuid::now_v7())
    .bind(role)
    .bind(member)
    .execute(pool)
    .await
    .unwrap();
}

#[allow(clippy::disallowed_methods)]
fn caller(member: Uuid) -> Caller {
    Caller::new(
        Subject::Member(member),
        Uuid::now_v7(),
        SystemTime::now(),
        vec![AuthMethod::Password],
    )
}

/// `message` sent by the member, as the authentication path (#30) would
/// put it.
fn request<T>(member: Uuid, message: T) -> Request<T> {
    let mut request = Request::new(message);
    request.extensions_mut().insert(caller(member));
    request
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_request_without_a_caller_is_unauthenticated(pool: PgPool) {
    let rpc = rpc(&pool).await;
    let status = rpc
        .get_self(Request::new(pb::GetSelfRequest {}))
        .await
        .unwrap_err();
    assert_eq!(status.code(), Code::Unauthenticated);
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_identity_admin_creates_and_reads_a_member(pool: PgPool) {
    let rpc = rpc(&pool).await;
    let admin = seed_member(&pool, "admin").await;
    grant(&pool, admin, IDENTITY_ADMIN_ROLE).await;

    let created = rpc
        .create_member(request(
            admin,
            pb::CreateMemberRequest {
                username: "alice".into(),
                display_name: "Alice".into(),
                locale: Some("en-US".into()),
                email: Some("alice@example.com".into()),
                email_verified: true,
            },
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(created.state, i32::from(pb::MemberState::Active));
    assert_eq!(created.username.as_deref(), Some("alice"));
    assert_eq!(created.contact_addresses.len(), 1);
    assert!(created.contact_addresses[0].verified);
    assert!(created.contact_addresses[0].is_primary);

    let fetched = rpc
        .get_member(request(
            admin,
            pb::GetMemberRequest {
                member_id: created.id.clone(),
            },
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(fetched, created);

    let own = rpc
        .get_self(request(
            Uuid::parse_str(&created.id).unwrap(),
            pb::GetSelfRequest {},
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(own, created);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_caller_without_permissions_is_denied(pool: PgPool) {
    let rpc = rpc(&pool).await;
    let nobody = seed_member(&pool, "nobody").await;
    let other = seed_member(&pool, "other").await;

    let status = rpc
        .get_member(request(
            nobody,
            pb::GetMemberRequest {
                member_id: other.to_string(),
            },
        ))
        .await
        .unwrap_err();
    assert_eq!(status.code(), Code::PermissionDenied);

    let status = rpc
        .create_member(request(
            nobody,
            pb::CreateMemberRequest {
                username: "mallory".into(),
                display_name: "Mallory".into(),
                locale: None,
                email: None,
                email_verified: false,
            },
        ))
        .await
        .unwrap_err();
    assert_eq!(status.code(), Code::PermissionDenied);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_malformed_member_id_is_invalid(pool: PgPool) {
    let rpc = rpc(&pool).await;
    let admin = seed_member(&pool, "admin").await;
    grant(&pool, admin, IDENTITY_ADMIN_ROLE).await;
    let status = rpc
        .get_member(request(
            admin,
            pb::GetMemberRequest {
                member_id: "not-a-uuid".into(),
            },
        ))
        .await
        .unwrap_err();
    assert_eq!(status.code(), Code::InvalidArgument);
}
