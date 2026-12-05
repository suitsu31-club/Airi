//! Who may grant and revoke which roles: root and secret only by root, the
//! last active root holder kept, identity admins unbounded below root,
//! maintainers bounded by what they hold; and the permission sync.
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
use membership::permissions::{PERMISSIONS, WriteGrants, WriteGroupGrants};
use membership::services::access::{
    GroupObject, GroupSubjectObject, HolderObject, OrgOrGroup, SubjectObject,
};
use membership::services::authz_cache::membership_db;
use membership::services::permission_sync::{PermissionSyncService, SyncPermissions, SyncReport};
use membership::services::resolver::PermissionResolver;
use membership::services::role::{
    CreateRole, GrantGroupRole, GrantOrganizationRole, ListGrantableGroupRoles, ListSubjectGrants,
    OrganizationGrantNames, RevokeGroupRole, RevokeOrganizationRole, RoleService,
    SetGroupGrantWindow, SetOrganizationGrantWindow, VALID_ROLE_NAME,
};
use membership::services::window::Window;
use rebac::{Action, AuthMethod, Caller, Object, Organization, PermissionSpec, Scope, Subject};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::SystemTime;
use uuid::Uuid;
use wakuwaku::deps::iggy::prelude::{Client, IggyClient};
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadOnly, ReadWrite};
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::{CheckOrder, Predicate, Proven, prove};

/// Who may list the roles grantable in a group.
type GrantableRoles = OrgOrGroup<WriteGrants, WriteGroupGrants, GroupObject>;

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

struct Fixture {
    pool: PgPool,
    roles: RoleService,
    sync: PermissionSyncService,
    resolver: PermissionResolver,
}

impl Fixture {
    /// No permissions stored yet.
    async fn empty(pool: PgPool) -> Self {
        let redis = redis().await;
        let resolver = PermissionResolver::new(
            Db::<PgSource, ReadOnly>::new(PgSource::new(pool.clone())),
            redis.clone(),
        );
        let db = membership_db(Db::new(PgSource::new(pool.clone())), redis);
        Self {
            roles: RoleService::new(db.clone(), publisher().await, resolver.clone()),
            sync: PermissionSyncService::new(db),
            pool,
            resolver,
        }
    }

    /// Every permission of this module, with the built-in roles' defaults.
    async fn new(pool: PgPool) -> Self {
        let fixture = Self::empty(pool).await;
        fixture
            .sync
            .process(SyncPermissions {
                specs: PERMISSIONS.to_vec(),
            })
            .await
            .unwrap();
        fixture
    }

    async fn execute(&self, sql: &'static str, binds: &[Uuid]) {
        let mut query = sqlx::query(sql);
        for bind in binds {
            query = query.bind(bind);
        }
        query.execute(&self.pool).await.unwrap();
    }

    /// An active member.
    async fn member(&self, username: &str) -> Subject {
        let id = Uuid::now_v7();
        self.execute(
            r#"INSERT INTO "membership"."subject" ("id", "kind") VALUES ($1, 'member')"#,
            &[id],
        )
        .await;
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

    /// `subject` holds the built-in organization role `role`.
    async fn hold(&self, subject: Subject, role: RoleId) {
        sqlx::query(
            r#"INSERT INTO "membership"."organization_role_grant"
               ("id", "role_id", "role_kind", "subject_id", "subject_kind")
               SELECT $1, "id", "kind", $3, 'member' FROM "membership"."role" WHERE "id" = $2"#,
        )
        .bind(Uuid::now_v7())
        .bind(role.0)
        .bind(subject.id())
        .execute(&self.pool)
        .await
        .unwrap();
    }

    /// An active member holding identity admin.
    async fn identity_admin(&self) -> Caller {
        let subject = self.member("admin").await;
        self.hold(subject, RoleId::IDENTITY_ADMIN).await;
        caller(subject)
    }

    /// A top-level group.
    async fn group(&self, slug: &str) -> GroupId {
        let id = Uuid::now_v7();
        sqlx::query(
            r#"INSERT INTO "membership"."group" ("id", "slug", "name") VALUES ($1, $2, $2)"#,
        )
        .bind(id)
        .bind(slug)
        .execute(&self.pool)
        .await
        .unwrap();
        GroupId(id)
    }

    /// `subject` becomes a direct member of `group`.
    async fn join(&self, group: GroupId, subject: Subject) {
        self.execute(
            r#"INSERT INTO "membership"."group_membership" ("group_id", "subject_id")
               VALUES ($1, $2)"#,
            &[group.0, subject.id()],
        )
        .await;
    }

    /// `subject` joins `group` and maintains it.
    async fn maintain(&self, group: GroupId, subject: Subject) {
        self.join(group, subject).await;
        self.execute(
            r#"INSERT INTO "membership"."group_role_grant" ("id", "role_id", "group_id", "subject_id")
               VALUES ($1, $2, $3, $4)"#,
            &[Uuid::now_v7(), RoleId::GROUP_MAINTAINER.0, group.0, subject.id()],
        )
        .await;
    }

    /// A permission no built-in role holds.
    async fn permission(&self, name: &str, scope: &str) {
        sqlx::query(
            r#"INSERT INTO "membership"."permission" ("name", "scope", "access")
               VALUES ($1, $2, 'write')"#,
        )
        .bind(name)
        .bind(scope)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    async fn guard<O, P>(&self, caller: &Caller, object: O) -> Proven<Action<O>, P>
    where
        O: Object,
        P: Predicate<Action<O>, Ctx = PermissionResolver>,
    {
        prove(
            Action::new(caller.clone(), object),
            &self.resolver,
            CheckOrder::Sequential,
        )
        .await
        .unwrap()
    }

    /// A custom role created by `admin`.
    async fn role(&self, admin: &Caller, name: &str, scope: Scope, permission: &str) -> RoleId {
        self.roles
            .process(CreateRole {
                guard: self.guard(admin, Organization).await,
                scope,
                name: VALID_ROLE_NAME.prove(name.to_owned()).unwrap(),
                description: String::new(),
                permissions: vec![permission.to_owned()],
            })
            .await
            .unwrap()
            .id
    }

    async fn revoke_root(&self, caller: &Caller, holder: Subject) -> Result<(), Error> {
        self.roles
            .process(RevokeOrganizationRole {
                guard: self.guard(caller, HolderObject::Subject(holder)).await,
                role: RoleId::ROOT,
            })
            .await
    }

    async fn grant_organization(
        &self,
        caller: &Caller,
        holder: Subject,
        role: RoleId,
    ) -> Result<(), Error> {
        self.roles
            .process(GrantOrganizationRole {
                guard: self.guard(caller, HolderObject::Subject(holder)).await,
                role,
                window: Window::default(),
            })
            .await
            .map(|_| ())
    }

    async fn grant_group(
        &self,
        caller: &Caller,
        group: GroupId,
        subject: Subject,
        role: RoleId,
    ) -> Result<(), Error> {
        self.roles
            .process(GrantGroupRole {
                guard: self
                    .guard(caller, GroupSubjectObject { group, subject })
                    .await,
                role,
                window: Window::default(),
            })
            .await
            .map(|_| ())
    }

    async fn count(&self, sql: &'static str, bind: Uuid) -> i64 {
        sqlx::query_scalar(sql)
            .bind(bind)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn root_keeps_its_last_active_holder(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    let first = fixture.member("first").await;
    fixture.hold(first, RoleId::ROOT).await;
    let root = caller(first);

    let last = fixture.revoke_root(&root, first).await;
    assert!(matches!(last, Err(Error::InvalidInput)), "{last:?}");

    // A suspended holder doesn't keep root alive.
    let suspended = fixture.member("suspended").await;
    fixture.hold(suspended, RoleId::ROOT).await;
    fixture
        .execute(
            r#"UPDATE "membership"."member" SET "state" = 'suspended' WHERE "id" = $1"#,
            &[suspended.id()],
        )
        .await;
    let still_last = fixture.revoke_root(&root, first).await;
    assert!(
        matches!(still_last, Err(Error::InvalidInput)),
        "{still_last:?}"
    );

    let second = fixture.member("second").await;
    fixture.hold(second, RoleId::ROOT).await;
    fixture.revoke_root(&root, first).await.unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_identity_admin_cannot_grant_root_or_secret(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    let admin = fixture.identity_admin().await;
    let target = fixture.member("target").await;

    for role in [RoleId::ROOT, RoleId::SECRET] {
        let granted = fixture.grant_organization(&admin, target, role).await;
        assert!(
            matches!(granted, Err(Error::PermissionsDenied)),
            "{granted:?}"
        );
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn root_grants_secret_to_members_only(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    let holder = fixture.member("root").await;
    fixture.hold(holder, RoleId::ROOT).await;
    let root = caller(holder);
    let target = fixture.member("target").await;

    fixture
        .grant_organization(&root, target, RoleId::SECRET)
        .await
        .unwrap();
    let authz = fixture
        .resolver
        .authz(target, SystemTime::now())
        .await
        .unwrap();
    assert!(authz.secret);

    let windowed = fixture
        .roles
        .process(GrantOrganizationRole {
            guard: fixture
                .guard(&root, HolderObject::Subject(fixture.member("other").await))
                .await,
            role: RoleId::SECRET,
            window: Window {
                from: None,
                until: membership::utils::time::utc(
                    SystemTime::now() + std::time::Duration::from_secs(3600),
                ),
            },
        })
        .await;
    assert!(matches!(windowed, Err(Error::InvalidInput)), "{windowed:?}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_identity_admin_grants_permissions_they_do_not_hold(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    fixture
        .permission("billing.invoices.write", "organization")
        .await;
    let admin = fixture.identity_admin().await;
    let billing = fixture
        .role(
            &admin,
            "Billing",
            Scope::Organization,
            "billing.invoices.write",
        )
        .await;
    let target = fixture.member("target").await;

    fixture
        .grant_organization(&admin, target, billing)
        .await
        .unwrap();

    let authz = fixture
        .resolver
        .authz(target, SystemTime::now())
        .await
        .unwrap();
    assert_eq!(authz.organization, ["billing.invoices.write"]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_maintainer_grants_only_what_they_hold(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    fixture.permission("wiki.pages.write", "group").await;
    let admin = fixture.identity_admin().await;
    let editor = fixture
        .role(&admin, "Wiki editor", Scope::Group, "wiki.pages.write")
        .await;
    let group = fixture.group("team").await;
    let maintainer = fixture.member("maintainer").await;
    fixture.maintain(group, maintainer).await;
    let member = fixture.member("member").await;
    fixture.join(group, member).await;
    let maintainer = caller(maintainer);

    let beyond = fixture
        .grant_group(&maintainer, group, member, editor)
        .await;
    assert!(
        matches!(beyond, Err(Error::PermissionsDenied)),
        "{beyond:?}"
    );

    fixture
        .grant_group(&maintainer, group, member, RoleId::GROUP_MAINTAINER)
        .await
        .unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_maintainer_rewindows_only_what_they_hold(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    fixture.permission("wiki.pages.write", "group").await;
    let admin = fixture.identity_admin().await;
    let editor = fixture
        .role(&admin, "Wiki editor", Scope::Group, "wiki.pages.write")
        .await;
    let group = fixture.group("team").await;
    let maintainer = fixture.member("maintainer").await;
    fixture.maintain(group, maintainer).await;
    let member = fixture.member("member").await;
    fixture.join(group, member).await;
    // The admin may grant it; the maintainer may not extend it.
    fixture
        .grant_group(&admin, group, member, editor)
        .await
        .unwrap();
    let window = Window {
        from: None,
        until: membership::utils::time::utc(
            SystemTime::now() + std::time::Duration::from_secs(3600),
        ),
    };
    let set_window = |caller: Caller| {
        let fixture = &fixture;
        async move {
            fixture
                .roles
                .process(SetGroupGrantWindow {
                    guard: fixture
                        .guard(
                            &caller,
                            GroupSubjectObject {
                                group,
                                subject: member,
                            },
                        )
                        .await,
                    role: editor,
                    window,
                })
                .await
                .map(|_| ())
        }
    };

    let beyond = set_window(caller(maintainer)).await;
    assert!(
        matches!(beyond, Err(Error::PermissionsDenied)),
        "{beyond:?}"
    );
    set_window(admin).await.unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_root_rewindows_secret_and_only_to_no_window(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    let holder = fixture.member("root").await;
    fixture.hold(holder, RoleId::ROOT).await;
    let root = caller(holder);
    let admin = fixture.identity_admin().await;
    let target = fixture.member("target").await;
    fixture.hold(target, RoleId::SECRET).await;
    let later = Window {
        from: None,
        until: membership::utils::time::utc(
            SystemTime::now() + std::time::Duration::from_secs(3600),
        ),
    };
    let set_window = |caller: Caller, window: Window| {
        let fixture = &fixture;
        async move {
            fixture
                .roles
                .process(SetOrganizationGrantWindow {
                    guard: fixture.guard(&caller, HolderObject::Subject(target)).await,
                    role: RoleId::SECRET,
                    window,
                })
                .await
                .map(|_| ())
        }
    };

    // An admin's guard can't name a secret holder (a privileged target), so
    // the service's own rule is checked on a member who holds nothing: the
    // role alone needs a root caller.
    let other = fixture.member("other").await;
    let by_admin = fixture
        .roles
        .process(SetOrganizationGrantWindow {
            guard: fixture.guard(&admin, HolderObject::Subject(other)).await,
            role: RoleId::SECRET,
            window: Window::default(),
        })
        .await;
    assert!(
        matches!(by_admin, Err(Error::PermissionsDenied)),
        "{by_admin:?}"
    );

    let windowed = set_window(root.clone(), later).await;
    assert!(matches!(windowed, Err(Error::InvalidInput)), "{windowed:?}");
    set_window(root, Window::default()).await.unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_last_maintainer_may_step_down(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    let group = fixture.group("team").await;
    let maintainer = fixture.member("maintainer").await;
    fixture.maintain(group, maintainer).await;

    fixture
        .roles
        .process(RevokeGroupRole {
            guard: fixture
                .guard(
                    &caller(maintainer),
                    GroupSubjectObject {
                        group,
                        subject: maintainer,
                    },
                )
                .await,
            role: RoleId::GROUP_MAINTAINER,
        })
        .await
        .unwrap();

    let authz = fixture
        .resolver
        .authz(maintainer, SystemTime::now())
        .await
        .unwrap();
    assert!(authz.group.is_empty());
}

/// The organization grants a member's groups hold: those of its groups and
/// the groups above them, through memberships open now.
#[sqlx::test(migrations = "../../migrations")]
async fn subject_grants_follow_the_groups_above(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    let alice = fixture.member("alice").await;
    let parent = fixture.group("parent").await;
    let team = fixture.group("team").await;
    fixture
        .execute(
            r#"UPDATE "membership"."group" SET "parent_id" = $1 WHERE "id" = $2"#,
            &[parent.0, team.0],
        )
        .await;
    let sibling = fixture.group("sibling").await;
    let past = fixture.group("past").await;
    fixture.maintain(team, alice).await;
    fixture
        .execute(
            r#"INSERT INTO "membership"."group_membership" ("group_id", "subject_id", "valid_from", "valid_until")
               VALUES ($1, $2, now() - interval '2 days', now() - interval '1 day')"#,
            &[past.0, alice.id()],
        )
        .await;
    for group in [parent, sibling, past] {
        fixture
            .execute(
                r#"INSERT INTO "membership"."organization_role_grant" ("id", "role_id", "role_kind", "group_id")
                   SELECT $1, "id", "kind", $3 FROM "membership"."role" WHERE "id" = $2"#,
                &[Uuid::now_v7(), RoleId::IDENTITY_ADMIN.0, group.0],
            )
            .await;
    }
    fixture.hold(alice, RoleId::IDENTITY_ADMIN).await;

    let alice_caller = caller(alice);
    let grants = fixture
        .roles
        .process(ListSubjectGrants {
            guard: fixture.guard(&alice_caller, SubjectObject(alice)).await,
        })
        .await
        .unwrap();

    let holders: Vec<_> = grants
        .organization
        .iter()
        .map(|grant| (grant.holder, grant.names.clone().unwrap()))
        .collect();
    assert_eq!(holders.len(), 2, "{holders:?}");
    let admin_name: String =
        sqlx::query_scalar(r#"SELECT "name" FROM "membership"."role" WHERE "id" = $1"#)
            .bind(RoleId::IDENTITY_ADMIN.0)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert!(holders.contains(&(
        HolderObject::Group(parent),
        OrganizationGrantNames {
            role_name: admin_name.clone(),
            group_name: Some("parent".into()),
        }
    )));
    assert!(holders.contains(&(
        HolderObject::Subject(alice),
        OrganizationGrantNames {
            role_name: admin_name,
            group_name: None,
        }
    )));

    let maintainer_name: String =
        sqlx::query_scalar(r#"SELECT "name" FROM "membership"."role" WHERE "id" = $1"#)
            .bind(RoleId::GROUP_MAINTAINER.0)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(grants.group.len(), 1);
    let names = grants.group[0].names.clone().unwrap();
    assert_eq!(names.role_name, maintainer_name);
    assert_eq!(names.group_name, "team");
    assert_eq!(names.username.as_deref(), Some("alice"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn maintainers_list_only_group_roles(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    let admin = fixture.identity_admin().await;
    let team = fixture.group("team").await;
    let maintainer = fixture.member("maintainer").await;
    fixture.maintain(team, maintainer).await;
    let plain = fixture.member("plain").await;
    fixture.join(team, plain).await;
    fixture.permission("custom.group.thing", "group").await;
    fixture.permission("custom.org.thing", "organization").await;
    let group_role = fixture
        .role(&admin, "Group helper", Scope::Group, "custom.group.thing")
        .await;
    let org_role = fixture
        .role(
            &admin,
            "Org helper",
            Scope::Organization,
            "custom.org.thing",
        )
        .await;

    let roles = fixture
        .roles
        .process(ListGrantableGroupRoles {
            guard: fixture.guard(&caller(maintainer), GroupObject(team)).await,
        })
        .await
        .unwrap();
    assert!(roles.iter().all(|role| role.scope == Scope::Group));
    assert!(roles.iter().any(|role| role.id == group_role));
    assert!(roles.iter().any(|role| role.id == RoleId::GROUP_MAINTAINER));
    assert!(!roles.iter().any(|role| role.id == org_role));

    let denied = prove::<_, GrantableRoles>(
        Action::new(caller(plain), GroupObject(team)),
        &fixture.resolver,
        CheckOrder::Sequential,
    )
    .await;
    assert!(denied.is_err());
}

#[sqlx::test(migrations = "../../migrations")]
async fn sync_writes_and_prunes_permissions(pool: PgPool) {
    let fixture = Fixture::empty(pool).await;
    let count_role = r#"SELECT count(*) FROM "membership"."role_permission" WHERE "role_id" = $1"#;

    let first = fixture
        .sync
        .process(SyncPermissions {
            specs: PERMISSIONS.to_vec(),
        })
        .await
        .unwrap();
    assert_eq!(
        first,
        SyncReport {
            upserted: 18,
            deleted: 0
        }
    );
    assert_eq!(
        fixture.count(count_role, RoleId::IDENTITY_ADMIN.0).await,
        14
    );
    assert_eq!(
        fixture.count(count_role, RoleId::GROUP_MAINTAINER.0).await,
        4
    );

    // Drop one of the group maintainer's permissions.
    let dropped = PermissionSpec::of::<WriteGroupGrants>();
    let kept: Vec<_> = PERMISSIONS
        .iter()
        .filter(|spec| spec.name != dropped.name)
        .cloned()
        .collect();
    let second = fixture
        .sync
        .process(SyncPermissions { specs: kept })
        .await
        .unwrap();
    assert_eq!(
        second,
        SyncReport {
            upserted: 17,
            deleted: 1
        }
    );
    let gone = sqlx::query_scalar::<_, i64>(
        r#"SELECT count(*) FROM "membership"."permission" WHERE "name" = $1"#,
    )
    .bind(dropped.name)
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(gone, 0);
    assert_eq!(
        fixture.count(count_role, RoleId::GROUP_MAINTAINER.0).await,
        3
    );
}
