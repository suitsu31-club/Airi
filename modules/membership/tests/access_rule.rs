//! Access rules: whom `CheckAccess` admits (the owner of a new resource,
//! then the groups, roles and everyone a rule names, honouring validity
//! windows and member states), that a change of the rule takes effect at
//! once, and who may read and change a rule.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database) and
//! Redis (`REDIS_URL`, default `redis://127.0.0.1:6379`).

use base::Error;
use base::entities::redis::RedisDb;
use kanau::processor::Processor;
use membership::entities::db::access_rule::ResourceKey;
use membership::entities::db::group::GroupId;
use membership::entities::db::member::MemberId;
use membership::entities::db::role::RoleId;
use membership::permissions::{PERMISSIONS, ReadAccessRules, WriteAccessRules};
use membership::services::access::{OwnerOr, ResourceObject};
use membership::services::access_rule::{
    AccessDecision, AccessRuleService, AllowReason, CheckAccess, CreateAccessRule,
    DeleteAccessRule, DenyReason, GetAccessRule, ResourceAccessService, SetAccessRule,
    WriteAccessRuleGuard,
};
use membership::services::authz_cache::membership_db;
use membership::services::permission_sync::{PermissionSyncService, SyncPermissions};
use membership::services::resolver::PermissionResolver;
use rebac::{Action, AuthMethod, Caller, Subject};
use sqlx::PgPool;
use std::time::SystemTime;
use uuid::Uuid;
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadOnly, ReadWrite};
use wakuwaku::proof::{CheckOrder, prove};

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

#[allow(clippy::disallowed_methods)]
fn caller(member: MemberId) -> Caller {
    Caller::new(
        Subject::Member(member.0),
        Uuid::now_v7(),
        SystemTime::now(),
        vec![AuthMethod::Password],
    )
}

/// A resource of `connection`'s kind, with a fresh ID.
fn application() -> ResourceKey {
    ResourceKey {
        kind: "connection.application".into(),
        id: Uuid::now_v7(),
    }
}

struct Fixture {
    pool: PgPool,
    resolver: PermissionResolver,
    rules: AccessRuleService,
    access: ResourceAccessService,
}

impl Fixture {
    /// Every permission of this module, with the built-in roles' defaults.
    async fn new(pool: PgPool) -> Self {
        let redis = redis().await;
        let resolver = PermissionResolver::new(
            Db::<PgSource, ReadOnly>::new(PgSource::new(pool.clone())),
            redis.clone(),
        );
        let db = membership_db(Db::new(PgSource::new(pool.clone())), redis);
        PermissionSyncService::new(db.clone())
            .process(SyncPermissions {
                specs: PERMISSIONS.to_vec(),
            })
            .await
            .unwrap();
        Self {
            rules: AccessRuleService::new(db.clone()),
            access: ResourceAccessService::new(db, resolver.clone()),
            resolver,
            pool,
        }
    }

    /// A member in `state` (`active` or `suspended`).
    async fn member(&self, username: &str, state: &str) -> MemberId {
        let id = Uuid::now_v7();
        sqlx::query(r#"INSERT INTO "membership"."subject" ("id", "kind") VALUES ($1, 'member')"#)
            .bind(id)
            .execute(&self.pool)
            .await
            .unwrap();
        sqlx::query(
            r#"INSERT INTO "membership"."member" ("id", "state", "username", "display_name")
               VALUES ($1, $2, $3, $3)"#,
        )
        .bind(id)
        .bind(state)
        .bind(username)
        .execute(&self.pool)
        .await
        .unwrap();
        MemberId(id)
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

    /// `member` becomes a direct member of `group`; the membership ended an
    /// hour ago if `ended`.
    async fn join(&self, group: GroupId, member: MemberId, ended: bool) {
        sqlx::query(
            r#"INSERT INTO "membership"."group_membership" ("group_id", "subject_id", "valid_until")
               VALUES ($1, $2, CASE WHEN $3 THEN (now() AT TIME ZONE 'UTC') - interval '1 hour' END)"#,
        )
        .bind(group.0)
        .bind(member.0)
        .bind(ended)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    /// Identity admin granted to `member`; the grant ended an hour ago if
    /// `ended`.
    async fn identity_admin(&self, member: MemberId, ended: bool) {
        sqlx::query(
            r#"INSERT INTO "membership"."organization_role_grant"
               ("id", "role_id", "role_kind", "subject_id", "subject_kind", "valid_until")
               VALUES ($1, $2, 'identity_admin', $3, 'member',
                       CASE WHEN $4 THEN (now() AT TIME ZONE 'UTC') - interval '1 hour' END)"#,
        )
        .bind(Uuid::now_v7())
        .bind(RoleId::IDENTITY_ADMIN.0)
        .bind(member.0)
        .bind(ended)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    /// `member` (a direct member of `group`) maintains it.
    async fn maintain(&self, group: GroupId, member: MemberId) {
        sqlx::query(
            r#"INSERT INTO "membership"."group_role_grant" ("id", "role_id", "group_id", "subject_id")
               VALUES ($1, $2, $3, $4)"#,
        )
        .bind(Uuid::now_v7())
        .bind(RoleId::GROUP_MAINTAINER.0)
        .bind(group.0)
        .bind(member.0)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    async fn create(&self, resource: &ResourceKey, owner: Option<MemberId>) -> Result<(), Error> {
        self.access
            .process(CreateAccessRule {
                resource: resource.clone(),
                owner: owner.map(|owner| Subject::Member(owner.0)),
            })
            .await
            .map(|_| ())
    }

    async fn check(&self, member: MemberId, resource: &ResourceKey) -> AccessDecision {
        self.access
            .process(CheckAccess {
                member,
                resource: resource.clone(),
            })
            .await
            .unwrap()
    }

    async fn write_guard(
        &self,
        member: MemberId,
        resource: &ResourceKey,
    ) -> Result<WriteAccessRuleGuard, Error> {
        prove::<_, OwnerOr<WriteAccessRules, ResourceObject>>(
            Action::new(caller(member), ResourceObject(resource.clone())),
            &self.resolver,
            CheckOrder::Sequential,
        )
        .await
        .map_err(Error::from)
    }

    async fn set(
        &self,
        by: MemberId,
        resource: &ResourceKey,
        everyone: bool,
        groups: Vec<GroupId>,
        roles: Vec<RoleId>,
    ) -> Result<(Vec<GroupId>, Vec<RoleId>), Error> {
        let guard = self.write_guard(by, resource).await?;
        let rule = self
            .rules
            .process(SetAccessRule {
                guard,
                everyone,
                groups,
                roles,
            })
            .await?;
        Ok((rule.groups, rule.roles))
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_rule_admits_its_owner_then_whom_it_names(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    let parent = fixture.group("parent", None).await;
    let child = fixture.group("child", Some(parent)).await;
    let other = fixture.group("other", None).await;

    let owner = fixture.member("owner", "active").await;
    let kid = fixture.member("kid", "active").await;
    fixture.join(child, kid, false).await;
    let left = fixture.member("left", "active").await;
    fixture.join(parent, left, true).await;
    let admin = fixture.member("admin", "active").await;
    fixture.identity_admin(admin, false).await;
    let lapsed = fixture.member("lapsed", "active").await;
    fixture.identity_admin(lapsed, true).await;
    let maintainer = fixture.member("maintainer", "active").await;
    fixture.join(other, maintainer, false).await;
    fixture.maintain(other, maintainer).await;
    let suspended = fixture.member("suspended", "suspended").await;
    fixture.join(parent, suspended, false).await;
    let outsider = fixture.member("outsider", "active").await;

    let app = application();
    assert_eq!(
        fixture.check(owner, &app).await,
        AccessDecision::Deny(DenyReason::UnknownResource)
    );
    fixture.create(&app, Some(owner)).await.unwrap();

    // A new rule admits its owner and nobody else.
    assert_eq!(
        fixture.check(owner, &app).await,
        AccessDecision::Allow(AllowReason::Owner)
    );
    for member in [kid, left, admin, lapsed, maintainer, outsider] {
        assert_eq!(
            fixture.check(member, &app).await,
            AccessDecision::Deny(DenyReason::NotAdmitted)
        );
    }
    assert_eq!(
        fixture.check(suspended, &app).await,
        AccessDecision::Deny(DenyReason::Inactive)
    );

    // The owner names a group and two roles; duplicates collapse. The
    // cached rule is dropped, so the change applies at once.
    let (groups, roles) = fixture
        .set(
            owner,
            &app,
            false,
            vec![parent, parent],
            vec![RoleId::GROUP_MAINTAINER, RoleId::IDENTITY_ADMIN],
        )
        .await
        .unwrap();
    assert_eq!(groups, vec![parent]);
    let mut expected = vec![RoleId::IDENTITY_ADMIN, RoleId::GROUP_MAINTAINER];
    expected.sort_unstable_by_key(|role| role.0);
    assert_eq!(roles, expected);

    // A member of a group under the named one counts.
    assert_eq!(
        fixture.check(kid, &app).await,
        AccessDecision::Allow(AllowReason::Group(parent))
    );
    assert_eq!(
        fixture.check(admin, &app).await,
        AccessDecision::Allow(AllowReason::Role(RoleId::IDENTITY_ADMIN))
    );
    // A group role counts too.
    assert_eq!(
        fixture.check(maintainer, &app).await,
        AccessDecision::Allow(AllowReason::Role(RoleId::GROUP_MAINTAINER))
    );
    // Ended windows don't.
    for member in [left, lapsed, outsider] {
        assert_eq!(
            fixture.check(member, &app).await,
            AccessDecision::Deny(DenyReason::NotAdmitted)
        );
    }
    assert_eq!(
        fixture.check(suspended, &app).await,
        AccessDecision::Deny(DenyReason::Inactive)
    );

    // Everyone: every active member, still not the suspended one.
    fixture
        .set(owner, &app, true, Vec::new(), Vec::new())
        .await
        .unwrap();
    assert_eq!(
        fixture.check(outsider, &app).await,
        AccessDecision::Allow(AllowReason::Everyone)
    );
    assert_eq!(
        fixture.check(suspended, &app).await,
        AccessDecision::Deny(DenyReason::Inactive)
    );

    // Deleting the rule, even twice, leaves the resource unknown.
    for _ in 0..2 {
        fixture
            .access
            .process(DeleteAccessRule {
                resource: app.clone(),
            })
            .await
            .unwrap();
    }
    assert_eq!(
        fixture.check(owner, &app).await,
        AccessDecision::Deny(DenyReason::UnknownResource)
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_owner_or_a_holder_of_the_permission_manages_a_rule(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    let owner = fixture.member("owner", "active").await;
    let admin = fixture.member("admin", "active").await;
    fixture.identity_admin(admin, false).await;
    let outsider = fixture.member("outsider", "active").await;
    let app = application();
    fixture.create(&app, Some(owner)).await.unwrap();

    assert!(fixture.write_guard(owner, &app).await.is_ok());
    assert!(fixture.write_guard(admin, &app).await.is_ok());
    assert!(matches!(
        fixture.write_guard(outsider, &app).await,
        Err(Error::PermissionsDenied)
    ));

    // An admin reads a rule nobody owns; an unknown resource isn't found.
    let unowned = application();
    fixture.create(&unowned, None).await.unwrap();
    let read = |resource: ResourceKey| {
        prove::<_, OwnerOr<ReadAccessRules, ResourceObject>>(
            Action::new(caller(admin), ResourceObject(resource)),
            &fixture.resolver,
            CheckOrder::Sequential,
        )
    };
    let guard = read(unowned.clone()).await.unwrap();
    let rule = fixture
        .rules
        .process(GetAccessRule { guard })
        .await
        .unwrap();
    assert_eq!(rule.owner, None);
    assert!(!rule.everyone && rule.groups.is_empty() && rule.roles.is_empty());
    let guard = read(application()).await.unwrap();
    assert!(matches!(
        fixture.rules.process(GetAccessRule { guard }).await,
        Err(Error::NotFound)
    ));

    // An unknown group, a second rule for a resource, a malformed kind.
    assert!(matches!(
        fixture
            .set(
                owner,
                &app,
                false,
                vec![GroupId(Uuid::now_v7())],
                Vec::new()
            )
            .await,
        Err(Error::InvalidInput)
    ));
    assert!(matches!(
        fixture.create(&app, None).await,
        Err(Error::InvalidInput)
    ));
    let malformed = ResourceKey {
        kind: "Connection/Application".into(),
        id: Uuid::now_v7(),
    };
    assert!(matches!(
        fixture.create(&malformed, None).await,
        Err(Error::InvalidInput)
    ));
}
