//! The reads `auth` signs a visitor in with: the member an identifier names,
//! and whether a member holds one of the roles a policy names.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database).

use kanau::processor::Processor;
use membership::entities::db::group::GroupId;
use membership::entities::db::member::MemberId;
use membership::entities::db::role::RoleId;
use membership::services::query::{FindSignInMember, HoldsAnyRole, MembershipQueryService};
use rebac::Subject;
use sqlx::PgPool;
use std::time::SystemTime;
use uuid::Uuid;
use wakuwaku::entity::Db;
use wakuwaku::entity::sqlx::backend::PgSource;

struct Fixture {
    pool: PgPool,
    query: MembershipQueryService,
}

impl Fixture {
    fn new(pool: PgPool) -> Self {
        Self {
            query: MembershipQueryService::new(Db::new(PgSource::new(pool.clone()))),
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

    async fn address(&self, member: MemberId, address: &str, verified: bool) {
        sqlx::query(
            r#"INSERT INTO "membership"."contact_address" ("id", "member_id", "address", "verified")
               VALUES ($1, $2, $3, $4)"#,
        )
        .bind(Uuid::now_v7())
        .bind(member.0)
        .bind(address)
        .bind(verified)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    async fn find(&self, identifier: &str) -> Option<MemberId> {
        self.query
            .process(FindSignInMember {
                identifier: identifier.to_owned(),
            })
            .await
            .unwrap()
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

    /// Identity admin granted to `member`, or to `group` when it is set;
    /// the grant ended an hour ago if `ended`.
    async fn identity_admin(&self, member: Option<MemberId>, group: Option<GroupId>, ended: bool) {
        sqlx::query(
            r#"INSERT INTO "membership"."organization_role_grant"
               ("id", "role_id", "role_kind", "subject_id", "subject_kind", "group_id", "valid_until")
               VALUES ($1, $2, 'identity_admin', $3, $4, $5,
                       CASE WHEN $6 THEN (now() AT TIME ZONE 'UTC') - interval '1 hour' END)"#,
        )
        .bind(Uuid::now_v7())
        .bind(RoleId::IDENTITY_ADMIN.0)
        .bind(member.map(|member| member.0))
        .bind(member.map(|_| "member"))
        .bind(group.map(|group| group.0))
        .bind(ended)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    /// `member` (a direct member of `group`) maintains it; the grant ended
    /// an hour ago if `ended`.
    async fn maintain(&self, group: GroupId, member: MemberId, ended: bool) {
        sqlx::query(
            r#"INSERT INTO "membership"."group_role_grant"
               ("id", "role_id", "group_id", "subject_id", "valid_until")
               VALUES ($1, $2, $3, $4,
                       CASE WHEN $5 THEN (now() AT TIME ZONE 'UTC') - interval '1 hour' END)"#,
        )
        .bind(Uuid::now_v7())
        .bind(RoleId::GROUP_MAINTAINER.0)
        .bind(group.0)
        .bind(member.0)
        .bind(ended)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    async fn holds(&self, member: MemberId, roles: &[RoleId]) -> bool {
        self.query
            .process(HoldsAnyRole {
                subject: Subject::Member(member.0),
                roles: roles.to_vec(),
                now: SystemTime::now(),
            })
            .await
            .unwrap()
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_identifier_names_an_active_member_by_username_or_verified_address(pool: PgPool) {
    let fixture = Fixture::new(pool);
    let ann = fixture.member("ann", "active").await;
    fixture.address(ann, "Ann@example.com", true).await;
    fixture.address(ann, "ann.alt@example.com", false).await;
    // Someone else claims Ann's address without verifying it.
    let carol = fixture.member("carol", "active").await;
    fixture.address(carol, "ann@example.com", false).await;
    let bob = fixture.member("bob", "suspended").await;
    fixture.address(bob, "bob@example.com", true).await;

    for identifier in ["ann", "ANN", "Ann@example.com", "ann@EXAMPLE.com"] {
        assert_eq!(fixture.find(identifier).await, Some(ann), "{identifier}");
    }
    assert_eq!(fixture.find("carol").await, Some(carol));
    for identifier in [
        "ann.alt@example.com",
        "bob",
        "bob@example.com",
        "nobody",
        "nobody@example.com",
        "",
    ] {
        assert_eq!(fixture.find(identifier).await, None, "{identifier}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_role_is_held_directly_or_through_a_group_above(pool: PgPool) {
    let fixture = Fixture::new(pool);
    let admin = [RoleId::IDENTITY_ADMIN];
    let parent = fixture.group("parent", None).await;
    let child = fixture.group("child", Some(parent)).await;
    fixture.identity_admin(None, Some(parent), false).await;

    let direct = fixture.member("direct", "active").await;
    fixture.identity_admin(Some(direct), None, false).await;
    let inherited = fixture.member("inherited", "active").await;
    fixture.join(child, inherited, false).await;
    let left = fixture.member("left", "active").await;
    fixture.join(child, left, true).await;
    let lapsed = fixture.member("lapsed", "active").await;
    fixture.identity_admin(Some(lapsed), None, true).await;
    let outsider = fixture.member("outsider", "active").await;

    assert!(fixture.holds(direct, &admin).await);
    assert!(fixture.holds(inherited, &admin).await);
    assert!(!fixture.holds(left, &admin).await);
    assert!(!fixture.holds(lapsed, &admin).await);
    assert!(!fixture.holds(outsider, &admin).await);
    // Another role, and no role at all.
    assert!(!fixture.holds(direct, &[RoleId::ROOT]).await);
    assert!(!fixture.holds(direct, &[]).await);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_group_role_is_held_while_its_grant_and_membership_are_open(pool: PgPool) {
    let fixture = Fixture::new(pool);
    let maintainer = [RoleId::GROUP_MAINTAINER];
    let team = fixture.group("team", None).await;

    let current = fixture.member("current", "active").await;
    fixture.join(team, current, false).await;
    fixture.maintain(team, current, false).await;
    let former = fixture.member("former", "active").await;
    fixture.join(team, former, false).await;
    fixture.maintain(team, former, true).await;
    let left = fixture.member("left", "active").await;
    fixture.join(team, left, true).await;
    fixture.maintain(team, left, false).await;
    let plain = fixture.member("plain", "active").await;
    fixture.join(team, plain, false).await;

    assert!(fixture.holds(current, &maintainer).await);
    assert!(!fixture.holds(former, &maintainer).await);
    assert!(!fixture.holds(left, &maintainer).await);
    assert!(!fixture.holds(plain, &maintainer).await);
    // Any of the listed roles is enough; a role of the other scope is not.
    assert!(
        fixture
            .holds(current, &[RoleId::ROOT, RoleId::GROUP_MAINTAINER])
            .await
    );
    assert!(!fixture.holds(current, &[RoleId::IDENTITY_ADMIN]).await);
}
