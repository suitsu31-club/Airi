//! Sessions: resolving and revoking them, their expiry, the reaction to the
//! member lifecycle, and who may manage another member's sessions.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`, with the stream `IGGY_STREAM`,
//! default `airi`, and the `auth_session` topic provisioned).

use auth::hooks::member_lifecycle::MemberLifecycleHook;
use auth::permissions::{ReadSessions, WriteSessions};
use auth::services::session::{
    CreateSession, CreatedSession, ExpireSessions, ListSessions, RevokeMemberSessions,
    RevokeOtherSessions, RevokeSession, SessionService,
};
use base::Error;
use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use kanau::processor::Processor;
use membership::events::member::{MemberDeleted, MemberSuspended};
use membership::services::access::{Allowed, MemberObject, SelfOr};
use membership::services::member::MemberId;
use membership::services::resolver::PermissionResolver;
use rebac::{Access, Action, AuthMethod, Caller, IsSelf, Object, Scope, Subject};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::SystemTime;
use uuid::Uuid;
use wakuwaku::ServiceCreation;
use wakuwaku::deps::iggy::prelude::{Client, IggyClient};
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::iggy::{EventHandler, Publisher};
use wakuwaku::proof::{CheckOrder, Predicate, Proven, prove};

const IDENTITY_ADMIN_ROLE: &str = "00000000-0000-7000-8000-000000000002";
const GROUP_MAINTAINER_ROLE: &str = "00000000-0000-7000-8000-000000000003";

struct Env {
    pool: PgPool,
    resolver: PermissionResolver,
    sessions: SessionService,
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
    seed_permissions(&pool).await;
    Env {
        sessions: SessionService::new(
            Db::new(PgSource::new(pool.clone())),
            redis,
            publisher,
            config,
        ),
        resolver,
        pool,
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

/// Grant the built-in organization role `role` to the member.
async fn grant(pool: &PgPool, member: MemberId, role: &str) {
    sqlx::query(
        r#"INSERT INTO "membership"."organization_role_grant"
               ("id", "role_id", "role_kind", "subject_id", "subject_kind")
           SELECT $1, "id", "kind", $3, 'member' FROM "membership"."role" WHERE "id" = $2::uuid"#,
    )
    .bind(Uuid::now_v7())
    .bind(role)
    .bind(member.0)
    .execute(pool)
    .await
    .unwrap();
}

/// The member, calling with the session `credential`.
#[allow(clippy::disallowed_methods)]
fn caller(member: MemberId, credential: Uuid) -> Caller {
    Caller::new(
        Subject::Member(member.0),
        credential,
        SystemTime::now(),
        vec![AuthMethod::Passkey],
    )
}

/// Prove `P` for `caller` acting on `object`, as a handler does.
async fn guard<O, P>(env: &Env, caller: Caller, object: O) -> Result<Proven<Action<O>, P>, Error>
where
    O: Object,
    P: Predicate<Action<O>, Ctx = PermissionResolver>,
{
    prove::<_, P>(
        Action::new(caller, object),
        &env.resolver,
        CheckOrder::Sequential,
    )
    .await
    .map_err(Error::from)
}

async fn sign_in(env: &Env, member: MemberId) -> CreatedSession {
    env.sessions
        .process(CreateSession {
            member,
            methods: vec![AuthMethod::Passkey],
            ip: Some("192.0.2.1".parse().unwrap()),
            user_agent: Some("test".into()),
        })
        .await
        .unwrap()
}

/// The member `token` resolves to, if any.
async fn resolve(env: &Env, token: &str) -> Option<MemberId> {
    env.sessions
        .process(auth::services::session::ResolveSession {
            token: token.to_owned(),
        })
        .await
        .unwrap()
        .map(|session| session.member)
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_created_session_resolves_until_it_is_revoked(pool: PgPool) {
    let env = env(pool).await;
    let member = seed_member(&env.pool, "alice").await;
    let created = sign_in(&env, member).await;
    assert!(created.token.starts_with("ses_"));

    let resolved = env
        .sessions
        .process(auth::services::session::ResolveSession {
            token: created.token.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resolved.id, created.session.id);
    assert_eq!(resolved.member, member);
    assert_eq!(resolved.methods, vec![AuthMethod::Passkey]);

    let own = guard::<_, IsSelf<PermissionResolver>>(
        &env,
        caller(member, created.session.id),
        MemberObject(member),
    )
    .await
    .unwrap();
    env.sessions
        .process(RevokeSession {
            guard: own,
            session: created.session.id,
        })
        .await
        .unwrap();
    // The first resolve cached the session: revoking must have dropped it.
    assert_eq!(resolve(&env, &created.token).await, None);
}

#[sqlx::test(migrations = "../../migrations")]
async fn revoking_other_sessions_keeps_the_callers(pool: PgPool) {
    let env = env(pool).await;
    let member = seed_member(&env.pool, "alice").await;
    let first = sign_in(&env, member).await;
    let second = sign_in(&env, member).await;
    let third = sign_in(&env, member).await;
    for session in [&first, &second, &third] {
        assert_eq!(resolve(&env, &session.token).await, Some(member));
    }

    let own = guard::<_, IsSelf<PermissionResolver>>(
        &env,
        caller(member, first.session.id),
        MemberObject(member),
    )
    .await
    .unwrap();
    let revoked = env
        .sessions
        .process(RevokeOtherSessions { guard: own })
        .await
        .unwrap();
    assert_eq!(revoked, 2);
    assert_eq!(resolve(&env, &first.token).await, Some(member));
    assert_eq!(resolve(&env, &second.token).await, None);
    assert_eq!(resolve(&env, &third.token).await, None);
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_idle_or_expired_session_ends(pool: PgPool) {
    let env = env(pool).await;
    let member = seed_member(&env.pool, "alice").await;
    let idle = sign_in(&env, member).await;
    let expired = sign_in(&env, member).await;
    let fresh = sign_in(&env, member).await;
    sqlx::query(
        r#"UPDATE "auth"."session"
           SET "last_seen_at" = (now() AT TIME ZONE 'UTC') - interval '8 days'
           WHERE "id" = $1"#,
    )
    .bind(idle.session.id)
    .execute(&env.pool)
    .await
    .unwrap();
    sqlx::query(
        r#"UPDATE "auth"."session"
           SET "expires_at" = (now() AT TIME ZONE 'UTC') - interval '1 minute'
           WHERE "id" = $1"#,
    )
    .bind(expired.session.id)
    .execute(&env.pool)
    .await
    .unwrap();

    assert_eq!(resolve(&env, &idle.token).await, None);
    assert_eq!(resolve(&env, &expired.token).await, None);

    let ended = env
        .sessions
        .process(ExpireSessions {
            now: SystemTime::now(),
        })
        .await
        .unwrap();
    assert_eq!(ended, 2);
    assert_eq!(resolve(&env, &fresh.token).await, Some(member));
}

#[sqlx::test(migrations = "../../migrations")]
async fn suspending_or_deleting_a_member_ends_its_sessions(pool: PgPool) {
    let env = env(pool).await;
    let hook = MemberLifecycleHook::create_service(env.sessions.clone());
    let suspended = seed_member(&env.pool, "suspended").await;
    let deleted = seed_member(&env.pool, "deleted").await;
    let suspended_session = sign_in(&env, suspended).await;
    let deleted_session = sign_in(&env, deleted).await;
    assert_eq!(
        resolve(&env, &suspended_session.token).await,
        Some(suspended)
    );
    assert_eq!(resolve(&env, &deleted_session.token).await, Some(deleted));

    let suspension = MemberSuspended {
        member_id: suspended.0,
    };
    let deletion = MemberDeleted {
        member_id: deleted.0,
        purge_after_unix_ms: 0,
    };
    // Delivery is at least once: a redelivered event changes nothing.
    for _ in 0..2 {
        EventHandler::<MemberSuspended>::handle(&hook, std::slice::from_ref(&suspension))
            .await
            .unwrap();
        EventHandler::<MemberDeleted>::handle(&hook, std::slice::from_ref(&deletion))
            .await
            .unwrap();
    }
    assert_eq!(resolve(&env, &suspended_session.token).await, None);
    assert_eq!(resolve(&env, &deleted_session.token).await, None);
}

#[sqlx::test(migrations = "../../migrations")]
async fn another_members_sessions_need_a_permission(pool: PgPool) {
    let env = env(pool).await;
    let target = seed_member(&env.pool, "target").await;
    let plain = seed_member(&env.pool, "plain").await;
    let admin = seed_member(&env.pool, "admin").await;
    grant(&env.pool, admin, IDENTITY_ADMIN_ROLE).await;
    let session = sign_in(&env, target).await;

    let read = guard::<_, SelfOr<ReadSessions, MemberObject>>(
        &env,
        caller(plain, Uuid::now_v7()),
        MemberObject(target),
    )
    .await;
    assert!(matches!(read, Err(Error::PermissionsDenied)));
    let write = guard::<_, Allowed<WriteSessions, MemberObject>>(
        &env,
        caller(plain, Uuid::now_v7()),
        MemberObject(target),
    )
    .await;
    assert!(matches!(write, Err(Error::PermissionsDenied)));

    let read = guard::<_, SelfOr<ReadSessions, MemberObject>>(
        &env,
        caller(admin, Uuid::now_v7()),
        MemberObject(target),
    )
    .await
    .unwrap();
    let listed = env
        .sessions
        .process(ListSessions { guard: read })
        .await
        .unwrap();
    assert_eq!(
        listed.iter().map(|view| view.id).collect::<Vec<_>>(),
        vec![session.session.id]
    );

    let write = guard::<_, Allowed<WriteSessions, MemberObject>>(
        &env,
        caller(admin, Uuid::now_v7()),
        MemberObject(target),
    )
    .await
    .unwrap();
    let revoked = env
        .sessions
        .process(RevokeMemberSessions { guard: write })
        .await
        .unwrap();
    assert_eq!(revoked, 1);
    assert_eq!(resolve(&env, &session.token).await, None);
}
