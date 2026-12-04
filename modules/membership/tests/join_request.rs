//! Join requests: who may approve one, the expiry and listing queries, and
//! the service's submit, approve and reject rules.
//!
//! The query tests need PostgreSQL only (`DATABASE_URL`; each test gets a
//! fresh database). The service tests also need Redis (`REDIS_URL`, default
//! `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`, default
//! `iggy://iggy:iggy@127.0.0.1:8090`, with the stream `IGGY_STREAM`, default
//! `airi`, and the `membership_*` topics provisioned). They keep the default
//! `@membership/join_request`, in the config cache every test database
//! shares.

use base::Error;
use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use kanau::processor::Processor;
use membership::entities::db::group::GroupId;
use membership::entities::db::join_request::{
    DeleteClosedJoinRequests, ExpireJoinRequests, JoinRequestApprovers, ListGroupJoinRequestsPage,
};
use membership::entities::db::member::MemberId;
use membership::entities::db::role::RoleId;
use membership::permissions::{PERMISSIONS, WriteGroupMembers, WriteGroups};
use membership::services::access::{GroupObject, GroupSubjectObject, MemberObject};
use membership::services::authz_cache::membership_db;
use membership::services::group::GroupMemberWrite;
use membership::services::join_request::{
    ApproveJoinRequest, JoinRequestError, JoinRequestService, JoinRequestState, JoinRequestView,
    ListJoinableGroups, RejectJoinRequest, ReviewJoinRequests, SubmitJoinRequest,
};
use membership::services::page::PageRequest;
use membership::services::resolver::PermissionResolver;
use membership::services::window::Window;
use rebac::{Access, Action, AuthMethod, Caller, IsSelf, Object, PermissionSpec, Scope, Subject};
use sqlx::PgPool;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::SystemTime;
use time::{OffsetDateTime, PrimitiveDateTime};
use uuid::Uuid;
use wakuwaku::deps::iggy::prelude::{Client, IggyClient};
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::{CheckOrder, Predicate, Proven, prove};

fn now() -> PrimitiveDateTime {
    let now = OffsetDateTime::now_utc();
    PrimitiveDateTime::new(now.date(), now.time())
}

fn db(pool: &PgPool) -> Db<PgSource, ReadWrite> {
    Db::new(PgSource::new(pool.clone()))
}

// ---- fixtures ----

/// A member in `state`.
async fn member(pool: &PgPool, username: &str, state: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO "membership"."subject" ("id", "kind") VALUES ($1, 'member')"#)
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."member" ("id", "state", "username", "display_name")
           VALUES ($1, $2, $3, $3)"#,
    )
    .bind(id)
    .bind(state)
    .bind(username)
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn active(pool: &PgPool, username: &str) -> Uuid {
    member(pool, username, "active").await
}

/// A group under `parent`, or a top-level one, accepting join requests.
async fn group(pool: &PgPool, slug: &str, parent: Option<Uuid>) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO "membership"."group" ("id", "slug", "name", "parent_id", "accepts_join_requests")
           VALUES ($1, $2, $2, $3, true)"#,
    )
    .bind(id)
    .bind(slug)
    .bind(parent)
    .execute(pool)
    .await
    .unwrap();
    id
}

/// `member` becomes a direct member of `group`; the membership ended an
/// hour ago if `ended`.
async fn join(pool: &PgPool, group: Uuid, member: Uuid, ended: bool) {
    sqlx::query(
        r#"INSERT INTO "membership"."group_membership" ("group_id", "subject_id", "valid_until")
           VALUES ($1, $2, CASE WHEN $3 THEN (now() AT TIME ZONE 'UTC') - interval '1 hour' END)"#,
    )
    .bind(group)
    .bind(member)
    .bind(ended)
    .execute(pool)
    .await
    .unwrap();
}

/// The organization role `role` (of kind `kind`) granted to `member`, or to
/// `group` when it is set.
async fn grant(pool: &PgPool, role: RoleId, kind: &str, member: Option<Uuid>, group: Option<Uuid>) {
    sqlx::query(
        r#"INSERT INTO "membership"."organization_role_grant"
           ("id", "role_id", "role_kind", "subject_id", "subject_kind", "group_id")
           VALUES ($1, $2, $3, $4, $5, $6)"#,
    )
    .bind(Uuid::now_v7())
    .bind(role.0)
    .bind(kind)
    .bind(member)
    .bind(member.map(|_| "member"))
    .bind(group)
    .execute(pool)
    .await
    .unwrap();
}

/// `member` (a direct member of `group`) maintains it; the grant ended an
/// hour ago if `ended`.
async fn maintain(pool: &PgPool, group: Uuid, member: Uuid, ended: bool) {
    sqlx::query(
        r#"INSERT INTO "membership"."group_role_grant"
           ("id", "role_id", "group_id", "subject_id", "valid_until")
           VALUES ($1, $2, $3, $4,
                   CASE WHEN $5 THEN (now() AT TIME ZONE 'UTC') - interval '1 hour' END)"#,
    )
    .bind(Uuid::now_v7())
    .bind(RoleId::GROUP_MAINTAINER.0)
    .bind(group)
    .bind(member)
    .bind(ended)
    .execute(pool)
    .await
    .unwrap();
}

/// Every permission of the module, held by the built-in roles as
/// `manage-tool permissions sync` sets them up.
async fn seed_permissions(pool: &PgPool) {
    for spec in PERMISSIONS {
        let (scope, role) = match spec.scope {
            Scope::Organization => ("organization", RoleId::IDENTITY_ADMIN),
            Scope::Group => ("group", RoleId::GROUP_MAINTAINER),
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
               SELECT "id", $2, "scope", "kind" FROM "membership"."role" WHERE "id" = $1"#,
        )
        .bind(role.0)
        .bind(spec.name)
        .execute(pool)
        .await
        .unwrap();
    }
}

/// A join request row, as the services would write it.
async fn request(
    pool: &PgPool,
    group: Uuid,
    member: Uuid,
    state: &str,
    expires_in_secs: i64,
    closed_secs_ago: Option<i64>,
) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO "membership"."join_request"
               ("id", "group_id", "member_id", "state", "expires_at", "closed_at")
           VALUES ($1, $2, $3, $4,
                   (now() AT TIME ZONE 'UTC') + $5 * interval '1 second',
                   (now() AT TIME ZONE 'UTC') - $6 * interval '1 second')"#,
    )
    .bind(id)
    .bind(group)
    .bind(member)
    .bind(state)
    .bind(expires_in_secs as f64)
    .bind(closed_secs_ago.map(|secs| secs as f64))
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn state_of(pool: &PgPool, id: Uuid) -> String {
    sqlx::query_scalar(r#"SELECT "state" FROM "membership"."join_request" WHERE "id" = $1"#)
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn is_member(pool: &PgPool, group: Uuid, member: Uuid) -> bool {
    sqlx::query_scalar(
        r#"SELECT EXISTS (SELECT 1 FROM "membership"."group_membership"
           WHERE "group_id" = $1 AND "subject_id" = $2)"#,
    )
    .bind(group)
    .bind(member)
    .fetch_one(pool)
    .await
    .unwrap()
}

// ---- the queries ----

#[sqlx::test(migrations = "../../migrations")]
async fn approvers_are_the_active_members_who_may_add_members_there(pool: PgPool) {
    seed_permissions(&pool).await;
    let parent = group(&pool, "parent", None).await;
    let child = group(&pool, "child", Some(parent)).await;
    let sibling = group(&pool, "sibling", None).await;
    let admins = group(&pool, "admins", None).await;
    let admins_team = group(&pool, "admins-team", Some(admins)).await;
    grant(
        &pool,
        RoleId::IDENTITY_ADMIN,
        "identity_admin",
        None,
        Some(admins),
    )
    .await;

    let root = active(&pool, "root").await;
    grant(&pool, RoleId::ROOT, "root", Some(root), None).await;
    let admin = active(&pool, "admin").await;
    grant(
        &pool,
        RoleId::IDENTITY_ADMIN,
        "identity_admin",
        Some(admin),
        None,
    )
    .await;
    // Identity admin through a group under the one holding the grant.
    let team_admin = active(&pool, "team-admin").await;
    join(&pool, admins_team, team_admin, false).await;
    // Maintains a group above the one asked for.
    let maintainer = active(&pool, "maintainer").await;
    join(&pool, parent, maintainer, false).await;
    maintain(&pool, parent, maintainer, false).await;

    // None of these may approve.
    let left_admins = active(&pool, "left-admins").await;
    join(&pool, admins, left_admins, true).await;
    let lapsed = active(&pool, "lapsed").await;
    join(&pool, parent, lapsed, false).await;
    maintain(&pool, parent, lapsed, true).await;
    let left_parent = active(&pool, "left-parent").await;
    join(&pool, parent, left_parent, true).await;
    maintain(&pool, parent, left_parent, false).await;
    let elsewhere = active(&pool, "elsewhere").await;
    join(&pool, sibling, elsewhere, false).await;
    maintain(&pool, sibling, elsewhere, false).await;
    let suspended = member(&pool, "suspended", "suspended").await;
    grant(
        &pool,
        RoleId::IDENTITY_ADMIN,
        "identity_admin",
        Some(suspended),
        None,
    )
    .await;
    let plain = active(&pool, "plain").await;
    join(&pool, child, plain, false).await;

    let approvers = |group: Uuid| {
        let db = db(&pool);
        async move {
            db.process(JoinRequestApprovers {
                group: GroupId(group),
                now: now(),
                groups_write: PermissionSpec::of::<WriteGroups>().name,
                members_write: PermissionSpec::of::<WriteGroupMembers>().name,
            })
            .await
            .unwrap()
            .into_iter()
            .map(|id| id.0)
            .collect::<BTreeSet<Uuid>>()
        }
    };
    assert_eq!(
        approvers(child).await,
        BTreeSet::from([root, admin, team_admin, maintainer])
    );
    // The maintainer of `parent` doesn't reach a group beside it.
    assert_eq!(
        approvers(sibling).await,
        BTreeSet::from([root, admin, team_admin, elsewhere])
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn expiry_closes_each_overdue_pending_request_once(pool: PgPool) {
    let club = group(&pool, "club", None).await;
    let ann = active(&pool, "ann").await;
    let bob = active(&pool, "bob").await;
    let cat = active(&pool, "cat").await;
    let overdue = request(&pool, club, ann, "pending", -60, None).await;
    let waiting = request(&pool, club, bob, "pending", 3600, None).await;
    let rejected = request(&pool, club, cat, "rejected", -60, Some(10)).await;
    let db = db(&pool);

    let expired = db.process(ExpireJoinRequests { now: now() }).await.unwrap();
    assert_eq!(expired.len(), 1);
    assert_eq!(expired[0].id, overdue);
    assert_eq!(expired[0].group_name, "club");
    assert_eq!(expired[0].member_id, MemberId(ann));
    assert_eq!(state_of(&pool, overdue).await, "expired");
    assert_eq!(state_of(&pool, waiting).await, "pending");
    assert_eq!(state_of(&pool, rejected).await, "rejected");
    assert!(
        db.process(ExpireJoinRequests { now: now() })
            .await
            .unwrap()
            .is_empty()
    );

    // Retention takes what closed before the cutoff, never a pending one.
    let old = request(&pool, club, cat, "approved", -60, Some(86_400)).await;
    let deleted = db
        .process(DeleteClosedJoinRequests {
            closed_before: now() - time::Duration::hours(1),
        })
        .await
        .unwrap();
    assert_eq!(deleted, 1);
    let left: Vec<Uuid> =
        sqlx::query_scalar(r#"SELECT "id" FROM "membership"."join_request" ORDER BY "id""#)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert!(!left.contains(&old));
    assert_eq!(left.len(), 3);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_group_lists_its_decidable_pending_requests_newest_first(pool: PgPool) {
    let club = group(&pool, "club", None).await;
    let other = group(&pool, "other", None).await;
    let names = ["ann", "bob", "cat", "dan", "eve"];
    let mut ids = Vec::new();
    for name in names {
        ids.push(active(&pool, name).await);
    }
    let first = request(&pool, club, ids[0], "pending", 3600, None).await;
    let second = request(&pool, club, ids[1], "pending", 3600, None).await;
    request(&pool, club, ids[2], "pending", -1, None).await;
    request(&pool, club, ids[3], "rejected", 3600, Some(1)).await;
    request(&pool, other, ids[4], "pending", 3600, None).await;

    let list = |before: Option<Uuid>, limit: i64| {
        let db = db(&pool);
        async move {
            db.process(ListGroupJoinRequestsPage {
                group: GroupId(club),
                now: now(),
                before,
                limit,
            })
            .await
            .unwrap()
            .into_iter()
            .map(|row| row.id)
            .collect::<Vec<Uuid>>()
        }
    };
    assert_eq!(list(None, 10).await, [second, first]);
    assert_eq!(list(None, 1).await, [second]);
    assert_eq!(list(Some(second), 10).await, [first]);
}

// ---- the service ----

struct Env {
    pool: PgPool,
    resolver: PermissionResolver,
    requests: JoinRequestService,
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
    seed_permissions(&pool).await;
    let resolver = PermissionResolver::new(Db::new(PgSource::new(pool.clone())), redis.clone());
    let config = ConfigLoader::new(Db::new(PgSource::new(pool.clone())), redis.clone());
    Env {
        requests: JoinRequestService::new(
            membership_db(db(&pool), redis.clone()),
            redis,
            publisher,
            config,
            resolver.clone(),
        ),
        resolver,
        pool,
    }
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

impl Env {
    async fn submit(&self, member: Uuid, group: Uuid) -> Result<JoinRequestView, JoinRequestError> {
        let guard =
            guard::<_, IsSelf<PermissionResolver>>(self, member, MemberObject(MemberId(member)))
                .await
                .unwrap();
        self.requests
            .process(SubmitJoinRequest {
                guard,
                group: GroupId(group),
            })
            .await
    }

    async fn approve(
        &self,
        approver: Uuid,
        group: Uuid,
        member: Uuid,
    ) -> Result<JoinRequestView, Error> {
        let object = GroupSubjectObject {
            group: GroupId(group),
            subject: Subject::Member(member),
        };
        let guard = guard::<_, GroupMemberWrite>(self, approver, object).await?;
        self.requests
            .process(ApproveJoinRequest {
                guard,
                window: Window::default(),
            })
            .await
    }

    async fn reject(
        &self,
        approver: Uuid,
        group: Uuid,
        member: Uuid,
    ) -> Result<JoinRequestView, Error> {
        let guard =
            guard::<_, ReviewJoinRequests>(self, approver, GroupObject(GroupId(group))).await?;
        self.requests
            .process(RejectJoinRequest {
                guard,
                member: MemberId(member),
            })
            .await
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_maintainer_approves_a_submitted_request_once(pool: PgPool) {
    let env = env(pool).await;
    let pool = &env.pool;
    let club = group(pool, "club", None).await;
    let closed = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO "membership"."group" ("id", "slug", "name") VALUES ($1, 'closed', 'closed')"#)
        .bind(closed)
        .execute(pool)
        .await
        .unwrap();
    let maintainer = active(pool, "maintainer").await;
    join(pool, club, maintainer, false).await;
    maintain(pool, club, maintainer, false).await;
    let ann = active(pool, "ann").await;

    // Only groups that accept requests are listed and can be asked.
    let guard = guard::<_, IsSelf<PermissionResolver>>(&env, ann, MemberObject(MemberId(ann)))
        .await
        .unwrap();
    let listed = env
        .requests
        .process(ListJoinableGroups {
            guard,
            page: PageRequest::default(),
        })
        .await
        .unwrap();
    assert_eq!(listed.items.len(), 1);
    assert_eq!(listed.items[0].id, GroupId(club));
    assert!(matches!(
        env.submit(ann, closed).await,
        Err(JoinRequestError::Internal(Error::NotFound))
    ));
    // A direct member can't ask.
    assert!(matches!(
        env.submit(maintainer, club).await,
        Err(JoinRequestError::Internal(Error::InvalidInput))
    ));

    let submitted = env.submit(ann, club).await.unwrap();
    assert_eq!(submitted.state, JoinRequestState::Pending);
    assert_eq!(submitted.group_name, "club");
    assert_eq!(submitted.username.as_deref(), Some("ann"));
    // One pending request per group.
    assert!(matches!(
        env.submit(ann, club).await,
        Err(JoinRequestError::Internal(Error::InvalidInput))
    ));
    // Asking isn't enough to decide.
    assert!(matches!(
        env.approve(ann, club, ann).await,
        Err(Error::PermissionsDenied)
    ));

    let approved = env.approve(maintainer, club, ann).await.unwrap();
    assert_eq!(approved.id, submitted.id);
    assert_eq!(approved.state, JoinRequestState::Approved);
    assert_eq!(approved.decided_by, Some(Subject::Member(maintainer)));
    assert!(approved.closed_at.is_some());
    assert!(is_member(pool, club, ann).await);
    assert!(matches!(
        env.approve(maintainer, club, ann).await,
        Err(Error::NotFound)
    ));
    assert!(matches!(
        env.reject(maintainer, club, ann).await,
        Err(Error::NotFound)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_rejected_request_adds_nothing_and_may_be_asked_again(pool: PgPool) {
    let env = env(pool).await;
    let pool = &env.pool;
    let club = group(pool, "club", None).await;
    let admin = active(pool, "admin").await;
    grant(
        pool,
        RoleId::IDENTITY_ADMIN,
        "identity_admin",
        Some(admin),
        None,
    )
    .await;
    let bob = active(pool, "bob").await;

    let first = env.submit(bob, club).await.unwrap();
    let rejected = env.reject(admin, club, bob).await.unwrap();
    assert_eq!(rejected.id, first.id);
    assert_eq!(rejected.state, JoinRequestState::Rejected);
    assert!(!is_member(pool, club, bob).await);

    let second = env.submit(bob, club).await.unwrap();
    assert_ne!(second.id, first.id);
    assert_eq!(state_of(pool, second.id).await, "pending");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_maintainer_cannot_approve_into_a_group_that_passes_down_more(pool: PgPool) {
    let env = env(pool).await;
    let pool = &env.pool;
    // Members of `inner` are identity admins; the maintainer of the group
    // above it is not.
    let top = group(pool, "top", None).await;
    let inner = group(pool, "inner", Some(top)).await;
    grant(
        pool,
        RoleId::IDENTITY_ADMIN,
        "identity_admin",
        None,
        Some(inner),
    )
    .await;
    let top_maintainer = active(pool, "top-maintainer").await;
    join(pool, top, top_maintainer, false).await;
    maintain(pool, top, top_maintainer, false).await;
    let cat = active(pool, "cat").await;

    let submitted = env.submit(cat, inner).await.unwrap();
    assert!(matches!(
        env.approve(top_maintainer, inner, cat).await,
        Err(Error::PermissionsDenied)
    ));
    assert_eq!(state_of(pool, submitted.id).await, "pending");
    assert!(!is_member(pool, inner, cat).await);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_member_runs_out_of_submissions(pool: PgPool) {
    let env = env(pool).await;
    let dan = active(&env.pool, "dan").await;
    // The default limit is 10 a day; refused submissions count too.
    for _ in 0..10 {
        assert!(matches!(
            env.submit(dan, Uuid::now_v7()).await,
            Err(JoinRequestError::Internal(Error::NotFound))
        ));
    }
    assert!(matches!(
        env.submit(dan, Uuid::now_v7()).await,
        Err(JoinRequestError::RateLimited {
            retry_after: Some(_)
        })
    ));
}
