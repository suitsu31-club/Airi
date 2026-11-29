//! What the resolver loads (organization grants through group ancestry,
//! validity windows, the moment the cache goes stale), and that a revoke
//! drops the cached permissions at once.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`; `IGGY_STREAM`, default `airi`,
//! with the `membership_*` topics provisioned).

use base::Error;
use base::entities::redis::RedisDb;
use kanau::processor::Processor;
use membership::entities::db::group::GroupId;
use membership::entities::db::role::RoleId;
use membership::entities::db::subject::subject_id;
use membership::entities::redis::authz::SUBJECT_AUTHZ;
use membership::permissions::{PERMISSIONS, ReadMembers};
use membership::services::access::HolderObject;
use membership::services::authz_cache::membership_db;
use membership::services::permission_sync::{PermissionSyncService, SyncPermissions};
use membership::services::resolver::PermissionResolver;
use membership::services::role::{GrantOrganizationRole, RevokeOrganizationRole, RoleService};
use membership::services::window::Window;
use membership::utils::time::{unix_ms, utc};
use rebac::{Action, AuthMethod, Caller, PermissionSpec, Resolver, Subject, Target};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::SystemTime;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::deps::iggy::prelude::{Client, IggyClient};
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadOnly, ReadWrite};
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::{CheckOrder, ValidateError, prove};

async fn redis() -> RedisDb<ReadWrite> {
    let connection = redis::Client::open(
        std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379".into()),
    )
    .unwrap()
    .get_connection_manager()
    .await
    .unwrap();
    Db::new(RedisSource::new(connection))
}

async fn publisher() -> Publisher {
    let client = IggyClient::from_connection_string(
        &std::env::var("IGGY_URL").unwrap_or_else(|_| "iggy://iggy:iggy@127.0.0.1:8090".into()),
    )
    .unwrap();
    client.connect().await.unwrap();
    Publisher::new(
        Arc::new(client),
        &std::env::var("IGGY_STREAM").unwrap_or_else(|_| "airi".into()),
    )
    .unwrap()
}

#[allow(clippy::disallowed_methods)]
fn caller(subject: Subject) -> Caller {
    Caller::new(
        subject,
        Uuid::now_v7(),
        SystemTime::now(),
        vec![AuthMethod::Password],
    )
}

/// `SystemTime::now()` moved by `offset_secs`, in UTC, whole seconds.
fn at(offset_secs: i64) -> PrimitiveDateTime {
    let now = utc(SystemTime::now()).unwrap();
    let at = now + time::Duration::seconds(offset_secs);
    at.replace_nanosecond(0).unwrap()
}

struct Fixture {
    pool: PgPool,
    redis: RedisDb<ReadWrite>,
    roles: RoleService,
    resolver: PermissionResolver,
}

impl Fixture {
    /// Every permission of this module, with the built-in roles' defaults.
    async fn new(pool: PgPool) -> Self {
        let redis = redis().await;
        let resolver = PermissionResolver::new(
            Db::<PgSource, ReadOnly>::new(PgSource::new(pool.clone())),
            redis.clone(),
        );
        let db = membership_db(Db::new(PgSource::new(pool.clone())), redis.clone());
        PermissionSyncService::new(db.clone())
            .process(SyncPermissions {
                specs: PERMISSIONS.to_vec(),
            })
            .await
            .unwrap();
        Self {
            roles: RoleService::new(db, publisher().await, resolver.clone()),
            pool,
            redis,
            resolver,
        }
    }

    /// An active member.
    async fn member(&self, username: &str) -> Subject {
        let id = Uuid::now_v7();
        sqlx::query(r#"INSERT INTO "membership"."subject" ("id", "kind") VALUES ($1, 'member')"#)
            .bind(id)
            .execute(&self.pool)
            .await
            .unwrap();
        sqlx::query(
            r#"INSERT INTO "membership"."member" ("id", "state", "username", "display_name")
               VALUES ($1, 'active', $2, $2)"#,
        )
        .bind(id)
        .bind(username)
        .execute(&self.pool)
        .await
        .unwrap();
        Subject::Member(id)
    }

    /// A group under `parent`, or a top-level one.
    async fn group(&self, slug: &str, parent: Option<GroupId>) -> GroupId {
        let id = Uuid::now_v7();
        sqlx::query(
            r#"INSERT INTO "membership"."group" ("id", "slug", "name", "parent_id")
               VALUES ($1, $2, $2, $3)"#,
        )
        .bind(id)
        .bind(slug)
        .bind(parent.map(|parent| parent.0))
        .execute(&self.pool)
        .await
        .unwrap();
        GroupId(id)
    }

    /// `subject` becomes a direct member of `group` for `window`.
    async fn join(&self, group: GroupId, subject: Subject, window: Window) {
        sqlx::query(
            r#"INSERT INTO "membership"."group_membership"
               ("group_id", "subject_id", "valid_from", "valid_until")
               VALUES ($1, $2, $3, $4)"#,
        )
        .bind(group.0)
        .bind(subject.id())
        .bind(window.from)
        .bind(window.until)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    /// `group` holds identity admin for `window`.
    async fn group_holds_identity_admin(&self, group: GroupId, window: Window) {
        sqlx::query(
            r#"INSERT INTO "membership"."organization_role_grant"
               ("id", "role_id", "role_kind", "group_id", "valid_from", "valid_until")
               VALUES ($1, $2, 'identity_admin', $3, $4, $5)"#,
        )
        .bind(Uuid::now_v7())
        .bind(RoleId::IDENTITY_ADMIN.0)
        .bind(group.0)
        .bind(window.from)
        .bind(window.until)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    /// `subject` (a direct member of `group`) maintains it.
    async fn maintain(&self, group: GroupId, subject: Subject) {
        sqlx::query(
            r#"INSERT INTO "membership"."group_role_grant" ("id", "role_id", "group_id", "subject_id")
               VALUES ($1, $2, $3, $4)"#,
        )
        .bind(Uuid::now_v7())
        .bind(RoleId::GROUP_MAINTAINER.0)
        .bind(group.0)
        .bind(subject.id())
        .execute(&self.pool)
        .await
        .unwrap();
    }

    /// An active member holding root.
    async fn root(&self) -> Caller {
        let subject = self.member("root").await;
        sqlx::query(
            r#"INSERT INTO "membership"."organization_role_grant"
               ("id", "role_id", "role_kind", "subject_id", "subject_kind")
               VALUES ($1, $2, 'root', $3, 'member')"#,
        )
        .bind(Uuid::now_v7())
        .bind(RoleId::ROOT.0)
        .bind(subject.id())
        .execute(&self.pool)
        .await
        .unwrap();
        caller(subject)
    }

    async fn can_read_members(&self, subject: Subject) -> Result<(), ValidateError<Error>> {
        self.resolver
            .resolve(
                &caller(subject),
                &PermissionSpec::of::<ReadMembers>(),
                Target::Organization,
            )
            .await
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_organization_grant_on_a_group_reaches_its_subgroups(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    let parent = fixture.group("parent", None).await;
    let child = fixture.group("child", Some(parent)).await;
    let member = fixture.member("member").await;
    fixture.join(child, member, Window::default()).await;
    fixture
        .group_holds_identity_admin(parent, Window::default())
        .await;

    let authz = fixture
        .resolver
        .authz(member, SystemTime::now())
        .await
        .unwrap();
    assert!(authz.active);
    assert!(
        authz
            .organization
            .iter()
            .any(|name| name == "membership.members.read")
    );
    assert_eq!(authz.organization.len(), 10);
    fixture.can_read_members(member).await.unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_membership_outside_its_window_gives_nothing(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    let group = fixture.group("team", None).await;
    fixture
        .group_holds_identity_admin(group, Window::default())
        .await;
    let early = fixture.member("early").await;
    fixture
        .join(
            group,
            early,
            Window {
                from: Some(at(3600)),
                until: None,
            },
        )
        .await;
    let late = fixture.member("late").await;
    fixture
        .join(
            group,
            late,
            Window {
                from: Some(at(-7200)),
                until: Some(at(-3600)),
            },
        )
        .await;

    for subject in [early, late] {
        let authz = fixture
            .resolver
            .authz(subject, SystemTime::now())
            .await
            .unwrap();
        assert!(authz.organization.is_empty(), "{authz:?}");
        assert!(matches!(
            fixture.can_read_members(subject).await,
            Err(ValidateError::Deny(_))
        ));
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_group_grant_needs_its_membership_in_window(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    let group = fixture.group("team", None).await;
    let current = fixture.member("current").await;
    fixture.join(group, current, Window::default()).await;
    fixture.maintain(group, current).await;
    let future = fixture.member("future").await;
    fixture
        .join(
            group,
            future,
            Window {
                from: Some(at(3600)),
                until: None,
            },
        )
        .await;
    fixture.maintain(group, future).await;

    let current = fixture
        .resolver
        .authz(current, SystemTime::now())
        .await
        .unwrap();
    assert_eq!(current.group.len(), 1);
    assert_eq!(current.group[0].anchor, group.0);
    assert_eq!(current.group[0].permissions.len(), 4);

    let future = fixture
        .resolver
        .authz(future, SystemTime::now())
        .await
        .unwrap();
    assert!(future.group.is_empty(), "{future:?}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_cache_goes_stale_when_the_next_window_opens(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    let parent = fixture.group("parent", None).await;
    let child = fixture.group("child", Some(parent)).await;
    let member = fixture.member("member").await;
    let soon = at(3600);
    fixture.join(child, member, Window::default()).await;
    fixture
        .group_holds_identity_admin(
            parent,
            Window {
                from: Some(at(7200)),
                until: None,
            },
        )
        .await;
    let other = fixture.group("other", None).await;
    fixture
        .join(
            other,
            member,
            Window {
                from: Some(soon),
                until: Some(at(10_800)),
            },
        )
        .await;

    let authz = fixture
        .resolver
        .authz(member, SystemTime::now())
        .await
        .unwrap();
    assert_eq!(authz.stale_at_unix_ms, Some(unix_ms(soon)));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_revoke_is_denied_at_once(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    let root = fixture.root().await;
    let member = fixture.member("member").await;
    let holder = HolderObject::Subject(member);
    let guard = |caller: &Caller| {
        prove(
            Action::new(caller.clone(), holder),
            &fixture.resolver,
            CheckOrder::Sequential,
        )
    };

    fixture
        .roles
        .process(GrantOrganizationRole {
            guard: guard(&root).await.unwrap(),
            role: RoleId::IDENTITY_ADMIN,
            window: Window::default(),
        })
        .await
        .unwrap();
    fixture.can_read_members(member).await.unwrap();
    let cached = fixture
        .redis
        .process(SUBJECT_AUTHZ.get(&subject_id(member)))
        .await
        .unwrap();
    assert!(cached.is_some_and(|authz| !authz.organization.is_empty()));

    fixture
        .roles
        .process(RevokeOrganizationRole {
            guard: guard(&root).await.unwrap(),
            role: RoleId::IDENTITY_ADMIN,
        })
        .await
        .unwrap();
    assert!(matches!(
        fixture.can_read_members(member).await,
        Err(ValidateError::Deny(_))
    ));
}
