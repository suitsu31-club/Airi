//! The group tree keeps its shape (no cycles, at most 7 levels, no orphaned
//! children), a maintainer can't pass down organization permissions it
//! lacks, and a subject counts as a member of every group above its own.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`; `IGGY_STREAM`, default `airi`,
//! with the `membership_*` topics provisioned).

use base::Error;
use base::entities::redis::RedisDb;
use kanau::processor::Processor;
use membership::entities::db::group::GroupId;
use membership::entities::db::member::FindActiveMemberByUsername;
use membership::permissions::PERMISSIONS;
use membership::services::access::{GroupObject, GroupSubjectObject, SubjectObject};
use membership::services::authz_cache::membership_db;
use membership::services::group::{
    AddGroupMember, CreateGroup, DeleteGroup, FindGroupCandidate, GroupCandidateRead, GroupService,
    ListSubjectGroups, MoveGroup, ParentGuard,
};
use membership::services::resolver::PermissionResolver;
use membership::services::window::Window;
use membership::utils::text::{VALID_DISPLAY_NAME, VALID_GROUP_DESCRIPTION, VALID_USERNAME};
use rebac::{Access, Action, AuthMethod, BuiltinRole, Caller, Organization, Scope, Subject};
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

const IDENTITY_ADMIN: &str = "00000000-0000-7000-8000-000000000002";
const GROUP_MAINTAINER: &str = "00000000-0000-7000-8000-000000000003";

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

/// The service and the resolver its guards are proven with.
struct Fixture {
    pool: PgPool,
    groups: GroupService,
    resolver: PermissionResolver,
}

impl Fixture {
    /// Every permission of this module, with the built-in roles' defaults.
    async fn new(pool: PgPool) -> Self {
        for spec in PERMISSIONS {
            let scope = match spec.scope {
                Scope::Organization => "organization",
                Scope::Group => "group",
            };
            let access = match spec.access {
                Access::Read => "read",
                Access::Write => "write",
            };
            sqlx::query(
                r#"INSERT INTO "membership"."permission" ("name", "scope", "access")
                   VALUES ($1, $2, $3)"#,
            )
            .bind(spec.name)
            .bind(scope)
            .bind(access)
            .execute(&pool)
            .await
            .unwrap();
            for role in spec.default_roles {
                let (role_id, role_kind) = match role {
                    BuiltinRole::IdentityAdmin => (IDENTITY_ADMIN, "identity_admin"),
                    BuiltinRole::GroupMaintainer => (GROUP_MAINTAINER, "group_maintainer"),
                };
                sqlx::query(
                    r#"INSERT INTO "membership"."role_permission"
                       ("role_id", "permission_name", "scope", "role_kind")
                       VALUES ($1::uuid, $2, $3, $4)"#,
                )
                .bind(role_id)
                .bind(spec.name)
                .bind(scope)
                .bind(role_kind)
                .execute(&pool)
                .await
                .unwrap();
            }
        }
        let redis = redis().await;
        let resolver = PermissionResolver::new(
            Db::<PgSource, ReadOnly>::new(PgSource::new(pool.clone())),
            redis.clone(),
        );
        let groups = GroupService::new(
            membership_db(Db::new(PgSource::new(pool.clone())), redis),
            publisher().await,
            resolver.clone(),
        );
        Self {
            pool,
            groups,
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

    /// An active member holding identity admin.
    async fn identity_admin(&self, username: &str) -> Caller {
        let subject = self.member(username).await;
        sqlx::query(
            r#"INSERT INTO "membership"."organization_role_grant"
               ("id", "role_id", "role_kind", "subject_id", "subject_kind")
               VALUES ($1, $2::uuid, 'identity_admin', $3, 'member')"#,
        )
        .bind(Uuid::now_v7())
        .bind(IDENTITY_ADMIN)
        .bind(subject.id())
        .execute(&self.pool)
        .await
        .unwrap();
        caller(subject)
    }

    /// `subject` becomes a direct member of `group`, holding group
    /// maintainer there.
    async fn maintain(&self, group: GroupId, subject: Subject) {
        sqlx::query(
            r#"INSERT INTO "membership"."group_membership" ("group_id", "subject_id")
               VALUES ($1, $2)"#,
        )
        .bind(group.0)
        .bind(subject.id())
        .execute(&self.pool)
        .await
        .unwrap();
        sqlx::query(
            r#"INSERT INTO "membership"."group_role_grant" ("id", "role_id", "group_id", "subject_id")
               VALUES ($1, $2::uuid, $3, $4)"#,
        )
        .bind(Uuid::now_v7())
        .bind(GROUP_MAINTAINER)
        .bind(group.0)
        .bind(subject.id())
        .execute(&self.pool)
        .await
        .unwrap();
    }

    async fn parent(&self, caller: &Caller, parent: Option<GroupId>) -> ParentGuard {
        match parent {
            None => ParentGuard::TopLevel(
                prove(
                    Action::new(caller.clone(), Organization),
                    &self.resolver,
                    CheckOrder::Sequential,
                )
                .await
                .unwrap(),
            ),
            Some(group) => ParentGuard::Under(
                prove(
                    Action::new(caller.clone(), GroupObject(group)),
                    &self.resolver,
                    CheckOrder::Sequential,
                )
                .await
                .unwrap(),
            ),
        }
    }

    async fn create(&self, caller: &Caller, slug: &str, parent: Option<GroupId>) -> GroupId {
        self.groups
            .process(CreateGroup {
                parent: self.parent(caller, parent).await,
                slug: VALID_USERNAME.prove(slug.to_owned()).unwrap(),
                name: VALID_DISPLAY_NAME.prove(slug.to_owned()).unwrap(),
                description: VALID_GROUP_DESCRIPTION.prove(String::new()).unwrap(),
            })
            .await
            .unwrap()
            .id
    }

    /// A chain of `levels` groups, top level first.
    async fn chain(&self, caller: &Caller, prefix: &str, levels: usize) -> Vec<GroupId> {
        let mut chain: Vec<GroupId> = Vec::new();
        for level in 1..=levels {
            let parent = chain.last().copied();
            chain.push(
                self.create(caller, &format!("{prefix}{level}"), parent)
                    .await,
            );
        }
        chain
    }

    async fn move_group(
        &self,
        caller: &Caller,
        group: GroupId,
        to: Option<GroupId>,
    ) -> Result<(), Error> {
        let guard = prove(
            Action::new(caller.clone(), GroupObject(group)),
            &self.resolver,
            CheckOrder::Sequential,
        )
        .await
        .unwrap();
        self.groups
            .process(MoveGroup {
                guard,
                to: self.parent(caller, to).await,
            })
            .await
            .map(|_| ())
    }

    async fn add_member(
        &self,
        caller: &Caller,
        group: GroupId,
        subject: Subject,
    ) -> Result<(), Error> {
        let guard = prove(
            Action::new(caller.clone(), GroupSubjectObject { group, subject }),
            &self.resolver,
            CheckOrder::Sequential,
        )
        .await
        .unwrap();
        self.groups
            .process(AddGroupMember {
                guard,
                window: Window::default(),
            })
            .await
            .map(|_| ())
    }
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

#[sqlx::test(migrations = "../../migrations")]
async fn a_group_cannot_move_under_its_own_subtree(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    let admin = fixture.identity_admin("admin").await;
    let chain = fixture.chain(&admin, "loop", 3).await;

    let under_grandchild = fixture.move_group(&admin, chain[0], Some(chain[2])).await;
    assert!(matches!(under_grandchild, Err(Error::InvalidInput)));
    let under_itself = fixture.move_group(&admin, chain[1], Some(chain[1])).await;
    assert!(matches!(under_itself, Err(Error::InvalidInput)));

    // Out of the subtree is fine.
    fixture.move_group(&admin, chain[2], None).await.unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_tree_stays_within_seven_levels(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    let admin = fixture.identity_admin("admin").await;
    let deep = fixture.chain(&admin, "deep", 7).await;
    let pair = fixture.chain(&admin, "pair", 2).await;

    // A child of the seventh level would be the eighth.
    let parent = fixture.parent(&admin, Some(deep[6])).await;
    let too_deep = fixture
        .groups
        .process(CreateGroup {
            parent,
            slug: VALID_USERNAME.prove("deep8".to_owned()).unwrap(),
            name: VALID_DISPLAY_NAME.prove("deep8".to_owned()).unwrap(),
            description: VALID_GROUP_DESCRIPTION.prove(String::new()).unwrap(),
        })
        .await;
    assert!(matches!(too_deep, Err(Error::InvalidInput)));

    // Two levels under the sixth reach depth 8.
    let depth_8 = fixture.move_group(&admin, pair[0], Some(deep[5])).await;
    assert!(matches!(depth_8, Err(Error::InvalidInput)));
    // Under the fifth they reach exactly 7.
    fixture
        .move_group(&admin, pair[0], Some(deep[4]))
        .await
        .unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_group_with_children_cannot_be_deleted(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    let admin = fixture.identity_admin("admin").await;
    let chain = fixture.chain(&admin, "family", 2).await;
    let delete = |group| {
        let fixture = &fixture;
        let admin = admin.clone();
        async move {
            let guard = prove(
                Action::new(admin, GroupObject(group)),
                &fixture.resolver,
                CheckOrder::Sequential,
            )
            .await
            .unwrap();
            fixture.groups.process(DeleteGroup { guard }).await
        }
    };

    assert!(matches!(delete(chain[0]).await, Err(Error::InvalidInput)));
    delete(chain[1]).await.unwrap();
    delete(chain[0]).await.unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_maintainer_cannot_pass_down_organization_permissions_it_lacks(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    let admin = fixture.identity_admin("admin").await;
    let chain = fixture.chain(&admin, "team", 3).await;
    let (top, middle, bottom) = (chain[0], chain[1], chain[2]);
    // The middle group passes `membership.roles.read` down to every member
    // of it or of a group under it.
    let role = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO "membership"."role" ("id", "kind", "scope", "name")
           VALUES ($1, 'custom', 'organization', 'Role reader')"#,
    )
    .bind(role)
    .execute(&fixture.pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."role_permission"
           ("role_id", "permission_name", "scope", "role_kind")
           VALUES ($1, 'membership.roles.read', 'organization', 'custom')"#,
    )
    .bind(role)
    .execute(&fixture.pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."organization_role_grant"
           ("id", "role_id", "role_kind", "group_id")
           VALUES ($1, $2, 'custom', $3)"#,
    )
    .bind(Uuid::now_v7())
    .bind(role)
    .bind(middle.0)
    .execute(&fixture.pool)
    .await
    .unwrap();
    // The maintainer of the top group is a member above the grant, so it
    // holds group permissions only.
    let maintainer = caller(fixture.member("maintainer").await);
    fixture.maintain(top, maintainer.subject()).await;
    let newcomer = fixture.member("newcomer").await;

    let escalation = fixture.add_member(&maintainer, bottom, newcomer).await;
    assert!(matches!(escalation, Err(Error::PermissionsDenied)));
    // Where nothing is passed down, the maintainer may add.
    fixture
        .add_member(&maintainer, top, newcomer)
        .await
        .unwrap();

    // The identity admin adds through its organization permission.
    fixture.add_member(&admin, bottom, newcomer).await.unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_subject_counts_as_a_member_of_the_groups_above_its_own(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    let admin = fixture.identity_admin("admin").await;
    let chain = fixture.chain(&admin, "org", 3).await;
    let sibling = fixture.create(&admin, "sibling", Some(chain[0])).await;
    let member = fixture.member("member").await;
    fixture.add_member(&admin, chain[2], member).await.unwrap();

    let guard = prove(
        Action::new(caller(member), SubjectObject(member)),
        &fixture.resolver,
        CheckOrder::Sequential,
    )
    .await
    .unwrap();
    let groups = fixture
        .groups
        .process(ListSubjectGroups { guard })
        .await
        .unwrap();

    assert_eq!(groups.direct.len(), 1);
    assert_eq!(groups.direct[0].group_id, chain[2]);
    assert_eq!(groups.direct[0].subject, member);
    let names = groups.direct[0].names.clone().unwrap();
    assert_eq!(names.group_slug, "org3");
    assert_eq!(names.group_name, "org3");
    assert_eq!(names.username.as_deref(), Some("member"));
    assert_eq!(names.display_name.as_deref(), Some("member"));
    let mut effective = groups.effective;
    effective.sort_by_key(|group| group.0);
    let mut expected = chain.clone();
    expected.sort_by_key(|group| group.0);
    assert_eq!(effective, expected);
    assert!(!effective.contains(&sibling));
}

#[sqlx::test(migrations = "../../migrations")]
async fn group_candidates_are_active_members_found_by_username(pool: PgPool) {
    let fixture = Fixture::new(pool).await;
    let admin = fixture.identity_admin("admin").await;
    let team = fixture.create(&admin, "team", None).await;

    // A custom group role holding only `membership.group.grants.write`.
    let granter_role = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO "membership"."role" ("id", "kind", "scope", "name")
           VALUES ($1, 'custom', 'group', 'Granter')"#,
    )
    .bind(granter_role)
    .execute(&fixture.pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."role_permission" ("role_id", "permission_name", "scope", "role_kind")
           VALUES ($1, 'membership.group.grants.write', 'group', 'custom')"#,
    )
    .bind(granter_role)
    .execute(&fixture.pool)
    .await
    .unwrap();
    let granter = fixture.member("granter").await;
    let plain = fixture.member("plain").await;
    for subject in [granter, plain] {
        sqlx::query(
            r#"INSERT INTO "membership"."group_membership" ("group_id", "subject_id")
               VALUES ($1, $2)"#,
        )
        .bind(team.0)
        .bind(subject.id())
        .execute(&fixture.pool)
        .await
        .unwrap();
    }
    sqlx::query(
        r#"INSERT INTO "membership"."group_role_grant" ("id", "role_id", "group_id", "subject_id")
           VALUES ($1, $2, $3, $4)"#,
    )
    .bind(Uuid::now_v7())
    .bind(granter_role)
    .bind(team.0)
    .bind(granter.id())
    .execute(&fixture.pool)
    .await
    .unwrap();

    let wanted = fixture.member("wanted").await;
    sqlx::query(
        r#"INSERT INTO "membership"."contact_address" ("id", "member_id", "address", "verified")
           VALUES ($1, $2, 'wanted@example.com', true)"#,
    )
    .bind(Uuid::now_v7())
    .bind(wanted.id())
    .execute(&fixture.pool)
    .await
    .unwrap();
    for (username, state) in [("invitee", "invited"), ("away", "suspended")] {
        let id = fixture.member(username).await.id();
        sqlx::query(r#"UPDATE "membership"."member" SET "state" = $2 WHERE "id" = $1"#)
            .bind(id)
            .bind(state)
            .execute(&fixture.pool)
            .await
            .unwrap();
    }

    let find = |username: &'static str| {
        let fixture = &fixture;
        async move {
            let guard = prove(
                Action::new(caller(granter), GroupObject(team)),
                &fixture.resolver,
                CheckOrder::Sequential,
            )
            .await
            .unwrap();
            fixture
                .groups
                .process(FindGroupCandidate {
                    guard,
                    username: VALID_USERNAME.prove(username.to_owned()).unwrap(),
                })
                .await
        }
    };

    let found = find("wanted").await.unwrap();
    assert_eq!(found.id.0, wanted.id());
    assert_eq!(found.username, "wanted");
    assert_eq!(found.display_name, "wanted");
    assert!(matches!(find("invitee").await, Err(Error::NotFound)));
    assert!(matches!(find("away").await, Err(Error::NotFound)));
    assert!(matches!(find("nobody").await, Err(Error::NotFound)));

    // An address is never a username: the lookup ignores contact addresses.
    let by_address = Db::<PgSource, ReadOnly>::new(PgSource::new(fixture.pool.clone()))
        .process(FindActiveMemberByUsername {
            username: "wanted@example.com".to_owned(),
        })
        .await
        .unwrap();
    assert_eq!(by_address, None);

    let denied = prove::<_, GroupCandidateRead>(
        Action::new(caller(plain), GroupObject(team)),
        &fixture.resolver,
        CheckOrder::Sequential,
    )
    .await;
    assert!(denied.is_err());
}
