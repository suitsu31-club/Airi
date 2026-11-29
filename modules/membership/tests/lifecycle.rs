//! The member and service-account lifecycle: creation, deletion and
//! restore, revoked invitations, the last root holder, and who may do what.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`, with the stream `IGGY_STREAM`,
//! default `airi`, and the `membership_*` topics provisioned).

use base::Error;
use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use kanau::processor::Processor;
use membership::permissions::PERMISSIONS;
use membership::permissions::{WriteMembers, WriteServiceAccounts};
use membership::services::access::{Allowed, MemberObject, SelfOr, ServiceAccountObject};
use membership::services::authz_cache::membership_db;
use membership::services::member::{
    AddContactAddress, CreateMember, DeleteMember, MemberDraft, MemberId, MemberService,
    MemberState, RestoreMember, RevokeInvitation, SuspendMember, UpdateMemberProfile,
};
use membership::services::resolver::PermissionResolver;
use membership::services::service_account::{
    CreateServiceAccount, DeleteServiceAccount, ReinstateServiceAccount, RestoreServiceAccount,
    ServiceAccountService, ServiceAccountState, SuspendServiceAccount,
};
use membership::utils::text::{VALID_DISPLAY_NAME, VALID_LOCALE, VALID_USERNAME};
use rebac::{Access, Action, AuthMethod, Caller, Object, Organization, Scope, Subject};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::SystemTime;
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
    accounts: ServiceAccountService,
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
    let db = membership_db(Db::new(PgSource::new(pool.clone())), redis);
    seed_permissions(&pool).await;
    Env {
        members: MemberService::new(
            db.clone(),
            publisher.clone(),
            resolver.clone(),
            config.clone(),
        ),
        accounts: ServiceAccountService::new(db, publisher, resolver.clone(), config),
        resolver,
        pool,
    }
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

/// Prove `P` for the member acting on `object`, as a handler does.
async fn guard<O, P>(env: &Env, member: Uuid, object: O) -> Result<Proven<Action<O>, P>, Error>
where
    O: Object,
    P: Predicate<Action<O>, Ctx = PermissionResolver>,
{
    prove::<_, P>(
        Action::new(caller(member), object),
        &env.resolver,
        CheckOrder::Sequential,
    )
    .await
    .map_err(Error::from)
}

fn text<P>(
    verifier: &wakuwaku::proof::PureVerifier<String, P, str>,
    value: &str,
) -> Proven<String, P> {
    verifier.prove(value.to_owned()).unwrap()
}

async fn count(pool: &PgPool, sql: &'static str, id: Uuid) -> i64 {
    sqlx::query_scalar(sql)
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn delete_then_restore_keeps_username_and_addresses(pool: PgPool) {
    let env = env(pool).await;
    let admin = seed_member(&env.pool, "admin").await;
    grant(&env.pool, admin, IDENTITY_ADMIN_ROLE).await;

    let created = env
        .members
        .process(CreateMember {
            guard: guard::<_, Allowed<WriteMembers, Organization>>(&env, admin, Organization)
                .await
                .unwrap(),
            draft: MemberDraft::Active {
                username: text(&VALID_USERNAME, "alice"),
                display_name: text(&VALID_DISPLAY_NAME, "Alice"),
                locale: Some(text(&VALID_LOCALE, "en-GB")),
                email: Some(("alice@example.com".parse().unwrap(), true)),
            },
        })
        .await
        .unwrap();
    assert_eq!(created.state, MemberState::Active);
    assert_eq!(created.contact_addresses.len(), 1);
    assert!(created.contact_addresses[0].is_primary);
    assert!(created.contact_addresses[0].verified);
    let alice = created.id;

    let added = env
        .members
        .process(AddContactAddress {
            guard: guard::<_, SelfOr<WriteMembers, MemberObject>>(&env, admin, MemberObject(alice))
                .await
                .unwrap(),
            address: "alice@work.example.com".parse().unwrap(),
            verified: false,
        })
        .await
        .unwrap();
    assert_eq!(added.contact_addresses.len(), 2);
    assert!(
        !added.contact_addresses[1].is_primary,
        "only the first address becomes primary"
    );

    let write =
        || guard::<_, Allowed<WriteMembers, MemberObject>>(&env, admin, MemberObject(alice));
    let deleted = env
        .members
        .process(DeleteMember {
            guard: write().await.unwrap(),
        })
        .await
        .unwrap();
    assert_eq!(deleted.state, MemberState::Deleted);
    assert!(deleted.deleted_at.is_some());
    assert!(matches!(
        env.members
            .process(DeleteMember {
                guard: write().await.unwrap(),
            })
            .await,
        Err(Error::InvalidInput)
    ));

    let restored = env
        .members
        .process(RestoreMember {
            guard: write().await.unwrap(),
        })
        .await
        .unwrap();
    assert_eq!(restored.state, MemberState::Active);
    assert_eq!(restored.deleted_at, None);
    assert_eq!(restored.username.as_deref(), Some("alice"));
    assert_eq!(restored.locale.as_deref(), Some("en-GB"));
    assert_eq!(restored.contact_addresses, added.contact_addresses);
}

#[sqlx::test(migrations = "../../migrations")]
async fn revoking_an_invitation_deletes_the_member(pool: PgPool) {
    let env = env(pool).await;
    let admin = seed_member(&env.pool, "admin").await;
    grant(&env.pool, admin, IDENTITY_ADMIN_ROLE).await;

    let invited = env
        .members
        .process(CreateMember {
            guard: guard::<_, Allowed<WriteMembers, Organization>>(&env, admin, Organization)
                .await
                .unwrap(),
            draft: MemberDraft::Invited {
                username: None,
                display_name: None,
                email: Some("invitee@example.com".parse().unwrap()),
            },
        })
        .await
        .unwrap();
    assert_eq!(invited.state, MemberState::Invited);
    let id = invited.id;
    let write = || guard::<_, Allowed<WriteMembers, MemberObject>>(&env, admin, MemberObject(id));

    assert!(
        matches!(
            env.members
                .process(DeleteMember {
                    guard: write().await.unwrap(),
                })
                .await,
            Err(Error::InvalidInput)
        ),
        "an invitation is revoked, not deleted"
    );
    env.members
        .process(RevokeInvitation {
            guard: write().await.unwrap(),
        })
        .await
        .unwrap();
    let subjects = r#"SELECT count(*) FROM "membership"."subject" WHERE "id" = $1"#;
    let addresses = r#"SELECT count(*) FROM "membership"."contact_address" WHERE "member_id" = $1"#;
    assert_eq!(count(&env.pool, subjects, id.0).await, 0);
    assert_eq!(count(&env.pool, addresses, id.0).await, 0);
    assert!(matches!(
        env.members
            .process(RevokeInvitation {
                guard: write().await.unwrap(),
            })
            .await,
        Err(Error::NotFound)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_last_active_root_holder_stays(pool: PgPool) {
    let env = env(pool).await;
    let root = seed_member(&env.pool, "root").await;
    grant(&env.pool, root, ROOT_ROLE).await;
    let write = |on: Uuid| {
        guard::<_, Allowed<WriteMembers, MemberObject>>(&env, root, MemberObject(MemberId(on)))
    };

    assert!(matches!(
        env.members
            .process(SuspendMember {
                guard: write(root).await.unwrap(),
            })
            .await,
        Err(Error::InvalidInput)
    ));
    assert!(matches!(
        env.members
            .process(DeleteMember {
                guard: write(root).await.unwrap(),
            })
            .await,
        Err(Error::InvalidInput)
    ));

    // With another active root holder, the first may go.
    let other = seed_member(&env.pool, "other-root").await;
    grant(&env.pool, other, ROOT_ROLE).await;
    let suspended = env
        .members
        .process(SuspendMember {
            guard: write(root).await.unwrap(),
        })
        .await
        .unwrap();
    assert_eq!(suspended.state, MemberState::Suspended);

    // The suspended holder doesn't count: the other is now the last one.
    assert!(matches!(
        env.members
            .process(DeleteMember {
                guard: guard::<_, Allowed<WriteMembers, MemberObject>>(
                    &env,
                    other,
                    MemberObject(MemberId(other))
                )
                .await
                .unwrap(),
            })
            .await,
        Err(Error::InvalidInput)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_caller_without_permissions_is_denied(pool: PgPool) {
    let env = env(pool).await;
    let bob = seed_member(&env.pool, "bob").await;
    let carol = seed_member(&env.pool, "carol").await;
    assert!(matches!(
        guard::<_, Allowed<WriteMembers, MemberObject>>(&env, bob, MemberObject(MemberId(carol)))
            .await,
        Err(Error::PermissionsDenied)
    ));
    assert!(matches!(
        guard::<_, Allowed<WriteMembers, Organization>>(&env, bob, Organization).await,
        Err(Error::PermissionsDenied)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_member_updates_its_own_profile(pool: PgPool) {
    let env = env(pool).await;
    let alice = seed_member(&env.pool, "alice").await;
    let bob = seed_member(&env.pool, "bob").await;
    let own = || {
        guard::<_, SelfOr<WriteMembers, MemberObject>>(&env, alice, MemberObject(MemberId(alice)))
    };

    let updated = env
        .members
        .process(UpdateMemberProfile {
            guard: own().await.unwrap(),
            display_name: Some(text(&VALID_DISPLAY_NAME, "Alice Liddell")),
            locale: Some(Some(text(&VALID_LOCALE, "ja"))),
        })
        .await
        .unwrap();
    assert_eq!(updated.display_name.as_deref(), Some("Alice Liddell"));
    assert_eq!(updated.locale.as_deref(), Some("ja"));

    let cleared = env
        .members
        .process(UpdateMemberProfile {
            guard: own().await.unwrap(),
            display_name: None,
            locale: Some(None),
        })
        .await
        .unwrap();
    assert_eq!(cleared.display_name.as_deref(), Some("Alice Liddell"));
    assert_eq!(cleared.locale, None);

    assert!(
        matches!(
            env.members
                .process(AddContactAddress {
                    guard: own().await.unwrap(),
                    address: "alice@example.com".parse().unwrap(),
                    verified: true,
                })
                .await,
            Err(Error::PermissionsDenied)
        ),
        "only an identity admin vouches for an address"
    );
    assert!(matches!(
        guard::<_, SelfOr<WriteMembers, MemberObject>>(&env, alice, MemberObject(MemberId(bob)))
            .await,
        Err(Error::PermissionsDenied)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn service_account_lifecycle(pool: PgPool) {
    let env = env(pool).await;
    let admin = seed_member(&env.pool, "admin").await;
    grant(&env.pool, admin, IDENTITY_ADMIN_ROLE).await;
    let create = || async {
        env.accounts
            .process(CreateServiceAccount {
                guard: guard::<_, Allowed<WriteServiceAccounts, Organization>>(
                    &env,
                    admin,
                    Organization,
                )
                .await
                .unwrap(),
                username: text(&VALID_USERNAME, "ci-bot"),
                display_name: text(&VALID_DISPLAY_NAME, "CI bot"),
            })
            .await
    };

    let created = create().await.unwrap();
    assert_eq!(created.state, ServiceAccountState::Active);
    assert!(matches!(create().await, Err(Error::InvalidInput)));
    let write = || {
        guard::<_, Allowed<WriteServiceAccounts, ServiceAccountObject>>(
            &env,
            admin,
            ServiceAccountObject(created.id),
        )
    };

    let suspended = env
        .accounts
        .process(SuspendServiceAccount {
            guard: write().await.unwrap(),
        })
        .await
        .unwrap();
    assert_eq!(suspended.state, ServiceAccountState::Suspended);
    let deleted = env
        .accounts
        .process(DeleteServiceAccount {
            guard: write().await.unwrap(),
        })
        .await
        .unwrap();
    assert_eq!(deleted.state, ServiceAccountState::Deleted);
    assert!(deleted.deleted_at.is_some());
    assert!(matches!(
        env.accounts
            .process(ReinstateServiceAccount {
                guard: write().await.unwrap(),
            })
            .await,
        Err(Error::InvalidInput)
    ));
    let restored = env
        .accounts
        .process(RestoreServiceAccount {
            guard: write().await.unwrap(),
        })
        .await
        .unwrap();
    assert_eq!(restored.state, ServiceAccountState::Active);
    assert_eq!(restored.deleted_at, None);
    assert_eq!(restored.username, "ci-bot");
}
