//! Invitations: both kinds created, inspected, redeemed and revoked, the
//! presets an individual one comes with, the invitation tree, activation
//! under a fixed username, the creator's authority at redemption, the
//! attempt limit, and the queries behind them.
//!
//! The query tests need PostgreSQL only (`DATABASE_URL`; each test gets a
//! fresh database). The service tests also need Redis (`REDIS_URL`, default
//! `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`, default
//! `iggy://iggy:iggy@127.0.0.1:8090`, with the stream `IGGY_STREAM`, default
//! `airi`, and the `membership_*` topics provisioned). They set the site's
//! register mode to `public_available`, in the config cache every test
//! database shares.

use base::Error;
use base::config::{RegisterMode, SiteMetadataConfig};
use base::entities::redis::RedisDb;
use base::services::config::{ConfigLoader, ConfigUpdater, UpdateConfig};
use kanau::processor::Processor;
use membership::entities::db::expiry::DeleteUnenrolledMembers;
use membership::entities::db::group::GroupId;
use membership::entities::db::invitation::{
    FindInvitationByToken, InvitationId, InvitationKind, ListInvitationsPage, UsePublicInvitation,
};
use membership::entities::db::invitation_tree::ListInvitationTreePage;
use membership::entities::db::member::{MemberId, MemberState};
use membership::entities::db::role::RoleId;
use membership::entities::db::subject::{SubjectId, SubjectKind};
use membership::entities::redis::authz::SUBJECT_AUTHZ;
use membership::permissions::{
    PERMISSIONS, ReadMembers, WriteGrants, WriteGroupGrants, WriteMembers,
};
use membership::services::access::{
    Allowed, GroupObject, GroupSubjectObject, HolderObject, OrgOrGroup,
};
use membership::services::authz_cache::membership_db;
use membership::services::group::{GroupMemberWrite, GroupService};
use membership::services::invitation::{
    CreateIndividualInvitation, CreatePublicInvitation, CreatedInvitation, InspectInvitation,
    InvitationError, InvitationService, InvitationStatus, InvitationView, InviteToGroup,
    ListInvitationTree, ListInvitations, PresetGroupGrant, PresetMembership,
    PresetOrganizationGrant, Presets, RedeemInvitation, Redeemed, RevokeInvitation,
};
use membership::services::member::{ActivateMember, MemberService};
use membership::services::page::PageRequest;
use membership::services::resolver::PermissionResolver;
use membership::services::role::RoleService;
use membership::services::window::Window;
use membership::utils::text::{VALID_DISPLAY_NAME, VALID_USERNAME};
use membership::utils::token;
use rebac::{Access, Action, AuthMethod, Caller, Object, Organization, Scope, Subject};
use sqlx::PgPool;
use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use time::{OffsetDateTime, PrimitiveDateTime};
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
const DAY: Duration = Duration::from_secs(86_400);
const HOUR: Duration = Duration::from_secs(3_600);

fn now() -> PrimitiveDateTime {
    let now = OffsetDateTime::now_utc();
    PrimitiveDateTime::new(now.date(), now.time())
}

/// `days` days from now (UTC).
fn in_days(days: i64) -> PrimitiveDateTime {
    now() + time::Duration::days(days)
}

/// A client address no other test uses: attempts are limited per /64 in the
/// Redis every test database shares.
fn client() -> IpAddr {
    IpAddr::V6(Ipv6Addr::from(Uuid::new_v4().as_u128()))
}

// ---- fixtures ----

/// A member in `state`, created `age` ago, whose display name is its
/// username.
async fn member(pool: &PgPool, username: Option<&str>, state: &str, age: Duration) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO "membership"."subject" ("id", "kind") VALUES ($1, 'member')"#)
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."member" ("id", "state", "username", "display_name", "created_at")
           VALUES ($1, $2, $3, $3, (now() AT TIME ZONE 'UTC') - $4 * interval '1 second')"#,
    )
    .bind(id)
    .bind(state)
    .bind(username)
    .bind(age.as_secs_f64())
    .execute(pool)
    .await
    .unwrap();
    id
}

/// An active member named `username`, created now.
async fn active(pool: &PgPool, username: &str) -> Uuid {
    member(pool, Some(username), "active", Duration::ZERO).await
}

async fn service_account(pool: &PgPool, username: &str) -> Uuid {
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
    id
}

async fn group(pool: &PgPool, slug: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO "membership"."group" ("id", "slug", "name") VALUES ($1, $2, $2)"#)
        .bind(id)
        .bind(slug)
        .execute(pool)
        .await
        .unwrap();
    id
}

/// An invitation row, as the services would write it.
struct Row {
    kind: &'static str,
    created_by: Option<Uuid>,
    member: Option<Uuid>,
    group: Option<Uuid>,
    max_uses: Option<i32>,
    use_count: i32,
    /// Seconds from now until it expires; negative once expired.
    expires_in: i64,
    revoked: bool,
}

impl Row {
    fn individual(created_by: Uuid, member: Uuid) -> Self {
        Self {
            kind: "individual",
            created_by: Some(created_by),
            member: Some(member),
            group: None,
            max_uses: None,
            use_count: 0,
            expires_in: 86_400,
            revoked: false,
        }
    }

    fn public(created_by: Uuid, group: Uuid) -> Self {
        Self {
            kind: "public",
            group: Some(group),
            member: None,
            ..Self::individual(created_by, Uuid::nil())
        }
    }
}

/// Insert `row` with a fresh token; returns its ID and the token.
async fn invitation(pool: &PgPool, row: Row) -> (InvitationId, String) {
    let id = Uuid::now_v7();
    let token = token::generate();
    sqlx::query(
        r#"INSERT INTO "membership"."invitation"
               ("id", "kind", "token_hash", "created_by", "member_id", "group_id", "max_uses",
                "use_count", "expires_at", "revoked_at")
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8,
                   (now() AT TIME ZONE 'UTC') + $9 * interval '1 second',
                   CASE WHEN $10 THEN now() AT TIME ZONE 'UTC' END)"#,
    )
    .bind(id)
    .bind(row.kind)
    .bind(&token::hash(&token).0[..])
    .bind(row.created_by)
    .bind(row.member)
    .bind(row.group)
    .bind(row.max_uses)
    .bind(row.use_count)
    .bind(row.expires_in as f64)
    .bind(row.revoked)
    .execute(pool)
    .await
    .unwrap();
    (InvitationId(id), token)
}

/// A row of the invitation tree.
async fn edge(pool: &PgPool, inviter: Uuid, invitee: Uuid) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO "membership"."invitation_tree" ("id", "inviter", "invitee")
           VALUES ($1, $2, $3)"#,
    )
    .bind(id)
    .bind(inviter)
    .bind(invitee)
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn exists(pool: &PgPool, sql: &'static str, id: Uuid) -> bool {
    sqlx::query_scalar(sql)
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

const SUBJECT_EXISTS: &str =
    r#"SELECT EXISTS (SELECT 1 FROM "membership"."subject" WHERE "id" = $1)"#;
const INVITATION_EXISTS: &str =
    r#"SELECT EXISTS (SELECT 1 FROM "membership"."invitation" WHERE "id" = $1)"#;
const INVITEE_HAS_ROW: &str =
    r#"SELECT EXISTS (SELECT 1 FROM "membership"."invitation_tree" WHERE "invitee" = $1)"#;

fn db(pool: &PgPool) -> Db<PgSource, ReadWrite> {
    Db::new(PgSource::new(pool.clone()))
}

// ---- the queries ----

#[sqlx::test(migrations = "../../migrations")]
async fn the_purge_takes_only_invited_members_past_their_window(pool: PgPool) {
    let creator = active(&pool, "creator").await;
    // A public redemption that never enrolled.
    let stale = member(&pool, None, "invited", 2 * DAY).await;
    edge(&pool, creator, stale).await;
    // The member of an individual invitation that hasn't expired.
    let waiting = member(&pool, None, "invited", 2 * DAY).await;
    invitation(&pool, Row::individual(creator, waiting)).await;
    // The member of one that expired.
    let lapsed = member(&pool, None, "invited", 2 * DAY).await;
    let (lapsed_invitation, _) = invitation(
        &pool,
        Row {
            expires_in: -60,
            ..Row::individual(creator, lapsed)
        },
    )
    .await;
    // Still within its window.
    let fresh = member(&pool, None, "invited", HOUR).await;
    // Joined long ago.
    let joined = member(&pool, Some("joined"), "active", 2 * DAY).await;
    edge(&pool, creator, joined).await;

    let purged = db(&pool)
        .process(DeleteUnenrolledMembers {
            created_before: now() - time::Duration::days(1),
            now: now(),
        })
        .await
        .unwrap();

    let purged: BTreeSet<Uuid> = purged.into_iter().map(|id| id.0).collect();
    assert_eq!(purged, BTreeSet::from([stale, lapsed]));
    for kept in [creator, waiting, fresh, joined] {
        assert!(exists(&pool, SUBJECT_EXISTS, kept).await);
    }
    assert!(!exists(&pool, INVITATION_EXISTS, lapsed_invitation.0).await);
    // The rows of those who never joined go; nothing is left half-empty.
    let orphans: i64 = sqlx::query_scalar(
        r#"SELECT count(*) FROM "membership"."invitation_tree" WHERE "invitee" IS NULL"#,
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(orphans, 0);
    assert!(exists(&pool, INVITEE_HAS_ROW, joined).await);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_public_invitation_is_used_only_while_it_is_open(pool: PgPool) {
    let creator = active(&pool, "creator").await;
    let club = group(&pool, "club").await;
    let public = || Row::public(creator, club);
    let (open, _) = invitation(
        &pool,
        Row {
            max_uses: Some(2),
            use_count: 1,
            ..public()
        },
    )
    .await;
    let (used_up, _) = invitation(
        &pool,
        Row {
            max_uses: Some(1),
            use_count: 1,
            ..public()
        },
    )
    .await;
    let (revoked, _) = invitation(
        &pool,
        Row {
            revoked: true,
            ..public()
        },
    )
    .await;
    let (expired, _) = invitation(
        &pool,
        Row {
            expires_in: -1,
            ..public()
        },
    )
    .await;
    let (unlimited, _) = invitation(
        &pool,
        Row {
            use_count: 100,
            ..public()
        },
    )
    .await;
    let invited = member(&pool, None, "invited", Duration::ZERO).await;
    let (individual, _) = invitation(&pool, Row::individual(creator, invited)).await;

    let db = db(&pool);
    let used = |id| {
        let db = db.clone();
        async move {
            db.process(UsePublicInvitation { id, now: now() })
                .await
                .unwrap()
        }
    };
    assert!(used(open).await);
    assert!(!used(open).await, "its last use is taken");
    assert!(!used(used_up).await);
    assert!(!used(revoked).await);
    assert!(!used(expired).await);
    assert!(used(unlimited).await);
    assert!(!used(individual).await);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_token_finds_its_invitation_with_its_inviter_member_and_group(pool: PgPool) {
    let club = group(&pool, "club").await;
    let robot = service_account(&pool, "robot").await;
    let (_, public_token) = invitation(&pool, Row::public(robot, club)).await;
    let admin = active(&pool, "admin").await;
    let ann = member(&pool, Some("ann"), "invited", Duration::ZERO).await;
    let (_, individual_token) = invitation(&pool, Row::individual(admin, ann)).await;
    let db = db(&pool);
    let find = |token: String| {
        let db = db.clone();
        async move {
            db.process(FindInvitationByToken {
                token_hash: token::hash(&token),
            })
            .await
            .unwrap()
        }
    };

    let public = find(public_token).await.unwrap();
    assert_eq!(public.kind, InvitationKind::Public);
    assert_eq!(public.created_by_kind, Some(SubjectKind::ServiceAccount));
    assert_eq!(public.inviter_name.as_deref(), Some("robot"));
    assert_eq!(public.group_name.as_deref(), Some("club"));
    assert_eq!(public.member_state, None);

    let individual = find(individual_token.clone()).await.unwrap();
    assert_eq!(individual.created_by_kind, Some(SubjectKind::Member));
    assert_eq!(individual.inviter_name.as_deref(), Some("admin"));
    assert_eq!(individual.member_state, Some(MemberState::Invited));
    assert_eq!(individual.member_username.as_deref(), Some("ann"));
    assert_eq!(individual.group_name, None);

    assert!(find(token::generate()).await.is_none());

    // The creator's purge leaves the invitation, without an inviter.
    sqlx::query(r#"DELETE FROM "membership"."subject" WHERE "id" = $1"#)
        .bind(admin)
        .execute(&pool)
        .await
        .unwrap();
    let orphan = find(individual_token).await.unwrap();
    assert_eq!(orphan.created_by, None);
    assert_eq!(orphan.created_by_kind, None);
    assert_eq!(orphan.inviter_name, None);
}

#[sqlx::test(migrations = "../../migrations")]
async fn invitations_are_listed_newest_first_with_their_members_state(pool: PgPool) {
    let admin = active(&pool, "admin").await;
    let invited = member(&pool, None, "invited", Duration::ZERO).await;
    let (individual, _) = invitation(&pool, Row::individual(admin, invited)).await;
    let club = group(&pool, "club").await;
    let (public, _) = invitation(&pool, Row::public(admin, club)).await;
    let db = db(&pool);

    let page = db
        .process(ListInvitationsPage {
            before: None,
            limit: 10,
        })
        .await
        .unwrap();
    let ids: Vec<InvitationId> = page.iter().map(|row| row.id).collect();
    assert_eq!(ids, [public, individual]);
    assert_eq!(page[0].member_state, None);
    assert_eq!(page[1].member_state, Some(MemberState::Invited));
    assert!(
        page.iter()
            .all(|row| row.created_by_kind == Some(SubjectKind::Member))
    );

    let rest = db
        .process(ListInvitationsPage {
            before: Some(public),
            limit: 10,
        })
        .await
        .unwrap();
    assert_eq!(rest.len(), 1);
    assert_eq!(rest[0].id, individual);
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_tree_lists_by_inviter_and_invitee_newest_first(pool: PgPool) {
    let ann = active(&pool, "ann").await;
    let bob = active(&pool, "bob").await;
    let [x, y, z] = [
        active(&pool, "x").await,
        active(&pool, "y").await,
        active(&pool, "z").await,
    ];
    let ann_x = edge(&pool, ann, x).await;
    let ann_y = edge(&pool, ann, y).await;
    let bob_z = edge(&pool, bob, z).await;
    let db = db(&pool);
    let list = |inviter: Option<Uuid>, invitee: Option<Uuid>, before: Option<Uuid>| {
        let db = db.clone();
        async move {
            db.process(ListInvitationTreePage {
                inviter: inviter.map(SubjectId),
                invitee: invitee.map(MemberId),
                before,
                limit: 10,
            })
            .await
            .unwrap()
            .into_iter()
            .map(|row| {
                assert_eq!(row.inviter_kind, Some(SubjectKind::Member));
                row.id
            })
            .collect::<Vec<_>>()
        }
    };

    assert_eq!(list(None, None, None).await, [bob_z, ann_y, ann_x]);
    assert_eq!(list(Some(ann), None, None).await, [ann_y, ann_x]);
    assert_eq!(list(None, Some(z), None).await, [bob_z]);
    assert!(list(Some(ann), Some(z), None).await.is_empty());
    assert_eq!(list(None, None, Some(bob_z)).await, [ann_y, ann_x]);
}

// ---- the service ----

struct Env {
    pool: PgPool,
    redis: RedisDb<ReadWrite>,
    resolver: PermissionResolver,
    invitations: InvitationService,
    members: MemberService,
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
    ConfigUpdater::new(db(&pool), redis.clone())
        .process(UpdateConfig {
            value: SiteMetadataConfig {
                site_register_mode: RegisterMode::PublicAvailable,
                ..SiteMetadataConfig::default()
            },
            by: None,
        })
        .await
        .unwrap();
    let resolver = PermissionResolver::new(Db::new(PgSource::new(pool.clone())), redis.clone());
    let config = ConfigLoader::new(Db::new(PgSource::new(pool.clone())), redis.clone());
    let membership = membership_db(db(&pool), redis.clone());
    Env {
        invitations: InvitationService::new(
            membership.clone(),
            redis.clone(),
            publisher.clone(),
            config.clone(),
            resolver.clone(),
            GroupService::new(membership.clone(), publisher.clone(), resolver.clone()),
            RoleService::new(membership.clone(), publisher.clone(), resolver.clone()),
        ),
        members: MemberService::new(membership, publisher, config),
        redis,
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

/// An active identity admin named `username`.
async fn identity_admin(pool: &PgPool, username: &str) -> Uuid {
    let id = active(pool, username).await;
    sqlx::query(
        r#"INSERT INTO "membership"."organization_role_grant"
               ("id", "role_id", "role_kind", "subject_id", "subject_kind")
           SELECT $1, "id", "kind", $3, 'member' FROM "membership"."role" WHERE "id" = $2::uuid"#,
    )
    .bind(Uuid::now_v7())
    .bind(IDENTITY_ADMIN_ROLE)
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    id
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
async fn guard<O, P>(env: &Env, member: Uuid, object: O) -> Proven<Action<O>, P>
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
    .unwrap()
}

fn text<P>(
    verifier: &wakuwaku::proof::PureVerifier<String, P, str>,
    value: &str,
) -> Proven<String, P> {
    verifier.prove(value.to_owned()).unwrap()
}

impl Env {
    async fn individual(
        &self,
        admin: Uuid,
        email: Option<&str>,
        username: Option<&str>,
    ) -> Result<CreatedInvitation, InvitationError> {
        self.invitations
            .process(CreateIndividualInvitation {
                guard: guard::<_, Allowed<WriteMembers, Organization>>(self, admin, Organization)
                    .await,
                member: MemberId::generate(),
                email: email.map(|address| address.parse().unwrap()),
                username: username.map(|name| text(&VALID_USERNAME, name)),
                display_name: None,
                presets: Presets::default(),
                expires_at: in_days(7),
            })
            .await
    }

    /// An individual invitation without an address whose member gets the ID
    /// `member` and starts with `presets`.
    async fn preset(
        &self,
        admin: Uuid,
        member: MemberId,
        presets: Presets,
    ) -> Result<CreatedInvitation, InvitationError> {
        self.invitations
            .process(CreateIndividualInvitation {
                guard: guard::<_, Allowed<WriteMembers, Organization>>(self, admin, Organization)
                    .await,
                member,
                email: None,
                username: None,
                display_name: None,
                presets,
                expires_at: in_days(7),
            })
            .await
    }

    /// `subject` joins `group` within `window`, proven for `admin`.
    async fn joins(
        &self,
        admin: Uuid,
        subject: Subject,
        group: Uuid,
        window: Window,
    ) -> PresetMembership {
        let object = GroupSubjectObject {
            group: GroupId(group),
            subject,
        };
        PresetMembership {
            guard: guard::<_, GroupMemberWrite>(self, admin, object).await,
            window,
        }
    }

    /// `member` holds the group role `role` in `group`, proven for `admin`.
    async fn holds_in(
        &self,
        admin: Uuid,
        member: MemberId,
        group: Uuid,
        role: &str,
    ) -> PresetGroupGrant {
        let object = GroupSubjectObject {
            group: GroupId(group),
            subject: Subject::Member(member.0),
        };
        PresetGroupGrant {
            guard: guard::<_, OrgOrGroup<WriteGrants, WriteGroupGrants, GroupSubjectObject>>(
                self, admin, object,
            )
            .await,
            role: RoleId(role.parse().unwrap()),
            window: Window::default(),
        }
    }

    /// `member` holds the organization role `role`, proven for `admin`.
    async fn holds(&self, admin: Uuid, member: MemberId, role: &str) -> PresetOrganizationGrant {
        let holder = HolderObject::Subject(Subject::Member(member.0));
        PresetOrganizationGrant {
            guard: guard::<_, Allowed<WriteGrants, HolderObject>>(self, admin, holder).await,
            role: RoleId(role.parse().unwrap()),
            window: Window::default(),
        }
    }

    async fn public(
        &self,
        admin: Uuid,
        group: Uuid,
        max_uses: Option<u32>,
    ) -> Result<CreatedInvitation, InvitationError> {
        self.invitations
            .process(CreatePublicInvitation {
                guard: guard::<_, Allowed<WriteMembers, Organization>>(self, admin, Organization)
                    .await,
                group: guard::<_, InviteToGroup>(self, admin, GroupObject(GroupId(group))).await,
                max_uses,
                expires_at: in_days(7),
            })
            .await
    }

    async fn redeem(&self, token: &str) -> Result<Redeemed, InvitationError> {
        self.invitations
            .process(RedeemInvitation {
                token: token.to_owned(),
                ip: client(),
            })
            .await
    }

    async fn revoke(&self, admin: Uuid, invitation: InvitationId) -> Result<(), InvitationError> {
        self.invitations
            .process(RevokeInvitation {
                guard: guard::<_, Allowed<WriteMembers, Organization>>(self, admin, Organization)
                    .await,
                invitation,
            })
            .await
    }

    async fn listed(&self, admin: Uuid, id: InvitationId) -> InvitationView {
        self.invitations
            .process(ListInvitations {
                guard: guard::<_, Allowed<ReadMembers, Organization>>(self, admin, Organization)
                    .await,
                page: PageRequest::default(),
            })
            .await
            .unwrap()
            .items
            .into_iter()
            .find(|invitation| invitation.id == id)
            .unwrap()
    }

    /// Who invited `invitee`, as the tree lists it.
    async fn inviter_of(&self, admin: Uuid, invitee: MemberId) -> Option<Subject> {
        let page = self
            .invitations
            .process(ListInvitationTree {
                guard: guard::<_, Allowed<ReadMembers, Organization>>(self, admin, Organization)
                    .await,
                inviter: None,
                invitee: Some(invitee),
                page: PageRequest::default(),
            })
            .await
            .unwrap();
        assert!(page.items.len() <= 1);
        page.items.into_iter().next().and_then(|edge| edge.inviter)
    }

    async fn member_state(&self, member: MemberId) -> String {
        sqlx::query_scalar(r#"SELECT "state" FROM "membership"."member" WHERE "id" = $1"#)
            .bind(member.0)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_individual_invitation_hands_over_its_member_until_it_is_active(pool: PgPool) {
    let env = env(pool).await;
    let admin = identity_admin(&env.pool, "admin").await;

    let created = env
        .individual(admin, Some("ann@example.com"), Some("ann"))
        .await
        .unwrap();
    assert_eq!(created.invitation.kind, InvitationKind::Individual);
    assert_eq!(created.invitation.status, InvitationStatus::Pending);
    assert_eq!(created.invitation.created_by, Some(Subject::Member(admin)));
    assert!(created.token.starts_with(token::INVITATION_PREFIX));
    assert_eq!(
        created.link,
        format!("http://localhost:5173/invitations/{}", created.token)
    );
    let member = created.invitation.member_id.unwrap();
    assert_eq!(env.member_state(member).await, "invited");
    let (verified, primary): (bool, bool) = sqlx::query_as(
        r#"SELECT "verified", "is_primary" FROM "membership"."contact_address"
           WHERE "member_id" = $1"#,
    )
    .bind(member.0)
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert!(!verified && primary);
    assert_eq!(
        env.inviter_of(admin, member).await,
        Some(Subject::Member(admin))
    );
    assert!(
        matches!(
            env.individual(admin, None, Some("ann")).await,
            Err(InvitationError::Internal(Error::InvalidInput))
        ),
        "the fixed username is reserved"
    );

    let preview = env
        .invitations
        .process(InspectInvitation {
            token: created.token.clone(),
            ip: client(),
        })
        .await
        .unwrap();
    assert_eq!(preview.kind, InvitationKind::Individual);
    assert_eq!(preview.inviter_name.as_deref(), Some("admin"));
    assert_eq!(preview.username.as_deref(), Some("ann"));
    for _ in 0..2 {
        let redeemed = env.redeem(&created.token).await.unwrap();
        assert_eq!(redeemed.member, member);
        assert_eq!(redeemed.username.as_deref(), Some("ann"));
    }

    assert!(matches!(
        env.members
            .process(ActivateMember {
                member,
                username: Some(text(&VALID_USERNAME, "bob")),
                display_name: Some(text(&VALID_DISPLAY_NAME, "Ann")),
            })
            .await,
        Err(Error::InvalidInput)
    ));
    let active = env
        .members
        .process(ActivateMember {
            member,
            username: None,
            display_name: Some(text(&VALID_DISPLAY_NAME, "Ann")),
        })
        .await
        .unwrap();
    assert_eq!(active.username.as_deref(), Some("ann"));
    assert_eq!(active.display_name.as_deref(), Some("Ann"));

    assert!(matches!(
        env.redeem(&created.token).await,
        Err(InvitationError::Unavailable)
    ));
    assert_eq!(
        env.listed(admin, created.invitation.id).await.status,
        InvitationStatus::Accepted
    );
    assert!(matches!(
        env.revoke(admin, created.invitation.id).await,
        Err(InvitationError::Internal(Error::InvalidInput))
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_public_invitation_creates_members_in_its_group_until_used_up(pool: PgPool) {
    let env = env(pool).await;
    let admin = identity_admin(&env.pool, "admin").await;
    let club = group(&env.pool, "club").await;

    let created = env.public(admin, club, Some(2)).await.unwrap();
    let preview = env
        .invitations
        .process(InspectInvitation {
            token: created.token.clone(),
            ip: client(),
        })
        .await
        .unwrap();
    assert_eq!(preview.kind, InvitationKind::Public);
    assert_eq!(preview.group_name.as_deref(), Some("club"));
    assert_eq!(preview.username, None);

    let first = env.redeem(&created.token).await.unwrap();
    let second = env.redeem(&created.token).await.unwrap();
    assert_ne!(first.member, second.member);
    assert!(matches!(
        env.redeem(&created.token).await,
        Err(InvitationError::Unavailable)
    ));
    for redeemed in [&first, &second] {
        assert_eq!(redeemed.username, None);
        assert_eq!(env.member_state(redeemed.member).await, "invited");
        let in_club: bool = sqlx::query_scalar(
            r#"SELECT EXISTS (SELECT 1 FROM "membership"."group_membership"
                              WHERE "group_id" = $1 AND "subject_id" = $2)"#,
        )
        .bind(club)
        .bind(redeemed.member.0)
        .fetch_one(&env.pool)
        .await
        .unwrap();
        assert!(in_club);
        assert_eq!(
            env.inviter_of(admin, redeemed.member).await,
            Some(Subject::Member(admin))
        );
    }
    let listed = env.listed(admin, created.invitation.id).await;
    assert_eq!(listed.status, InvitationStatus::UsedUp);
    assert_eq!((listed.use_count, listed.max_uses), (2, Some(2)));
}

#[sqlx::test(migrations = "../../migrations")]
async fn revoking_withdraws_an_invitation(pool: PgPool) {
    let env = env(pool).await;
    let admin = identity_admin(&env.pool, "admin").await;

    // An individual invitation goes with its member, its address and its
    // row of the tree.
    let individual = env
        .individual(admin, Some("ann@example.com"), None)
        .await
        .unwrap();
    let member = individual.invitation.member_id.unwrap();
    env.revoke(admin, individual.invitation.id).await.unwrap();
    assert!(!exists(&env.pool, SUBJECT_EXISTS, member.0).await);
    assert!(!exists(&env.pool, INVITATION_EXISTS, individual.invitation.id.0).await);
    assert!(!exists(&env.pool, INVITEE_HAS_ROW, member.0).await);
    assert!(matches!(
        env.redeem(&individual.token).await,
        Err(InvitationError::Unavailable)
    ));
    assert!(matches!(
        env.revoke(admin, individual.invitation.id).await,
        Err(InvitationError::Internal(Error::NotFound))
    ));

    // A public one stops working; the members it created stay.
    let club = group(&env.pool, "club").await;
    let public = env.public(admin, club, None).await.unwrap();
    let joined = env.redeem(&public.token).await.unwrap();
    env.revoke(admin, public.invitation.id).await.unwrap();
    assert!(matches!(
        env.redeem(&public.token).await,
        Err(InvitationError::Unavailable)
    ));
    assert!(exists(&env.pool, SUBJECT_EXISTS, joined.member.0).await);
    assert_eq!(
        env.listed(admin, public.invitation.id).await.status,
        InvitationStatus::Revoked
    );
    assert!(matches!(
        env.revoke(admin, public.invitation.id).await,
        Err(InvitationError::Internal(Error::InvalidInput))
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_public_invitation_stops_once_its_creator_may_not_invite(pool: PgPool) {
    let env = env(pool).await;
    let admin = identity_admin(&env.pool, "admin").await;
    let club = group(&env.pool, "club").await;
    let created = env.public(admin, club, None).await.unwrap();
    env.redeem(&created.token).await.unwrap();

    sqlx::query(r#"UPDATE "membership"."member" SET "state" = 'suspended' WHERE "id" = $1"#)
        .bind(admin)
        .execute(&env.pool)
        .await
        .unwrap();
    env.redis
        .process(SUBJECT_AUTHZ.remove(&SubjectId(admin)))
        .await
        .unwrap();

    assert!(matches!(
        env.redeem(&created.token).await,
        Err(InvitationError::Unavailable)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn attempts_are_limited_per_client_address(pool: PgPool) {
    let env = env(pool).await;
    let ip = client();
    let inspect = || {
        env.invitations.process(InspectInvitation {
            token: token::generate(),
            ip,
        })
    };
    // `@membership/invitation`'s default: 30 attempts.
    for _ in 0..30 {
        assert!(matches!(inspect().await, Err(InvitationError::Unavailable)));
    }
    assert!(matches!(
        inspect().await,
        Err(InvitationError::RateLimited {
            retry_after: Some(_)
        })
    ));
    // Another address is not affected.
    assert!(matches!(
        env.redeem(&token::generate()).await,
        Err(InvitationError::Unavailable)
    ));
}

/// The roles `member` holds, in its groups and over the organization.
async fn roles_of(pool: &PgPool, member: MemberId) -> BTreeSet<String> {
    sqlx::query_scalar(
        r#"SELECT "role_id"::text FROM "membership"."group_role_grant" WHERE "subject_id" = $1
           UNION ALL
           SELECT "role_id"::text FROM "membership"."organization_role_grant"
           WHERE "subject_id" = $1"#,
    )
    .bind(member.0)
    .fetch_all(pool)
    .await
    .unwrap()
    .into_iter()
    .collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn presets_come_with_an_individual_invitation_or_not_at_all(pool: PgPool) {
    let env = env(pool).await;
    let admin = identity_admin(&env.pool, "admin").await;
    let club = group(&env.pool, "club").await;
    let month = Window {
        from: None,
        until: Some(in_days(30)),
    };

    let member = MemberId::generate();
    let presets = Presets {
        memberships: vec![
            env.joins(admin, Subject::Member(member.0), club, month)
                .await,
        ],
        group_grants: vec![
            env.holds_in(admin, member, club, GROUP_MAINTAINER_ROLE)
                .await,
        ],
        organization_grants: vec![env.holds(admin, member, IDENTITY_ADMIN_ROLE).await],
    };
    let created = env.preset(admin, member, presets).await.unwrap();
    assert_eq!(created.invitation.member_id, Some(member));
    let windowed: bool = sqlx::query_scalar(
        r#"SELECT "valid_until" IS NOT NULL FROM "membership"."group_membership"
           WHERE "group_id" = $1 AND "subject_id" = $2"#,
    )
    .bind(club)
    .bind(member.0)
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert!(windowed);
    assert_eq!(
        roles_of(&env.pool, member).await,
        BTreeSet::from([
            GROUP_MAINTAINER_ROLE.to_owned(),
            IDENTITY_ADMIN_ROLE.to_owned()
        ])
    );

    // Only root grants root: the membership already added goes back with
    // the invitation and its member.
    let refused = MemberId::generate();
    let presets = Presets {
        memberships: vec![
            env.joins(admin, Subject::Member(refused.0), club, Window::default())
                .await,
        ],
        organization_grants: vec![env.holds(admin, refused, ROOT_ROLE).await],
        ..Presets::default()
    };
    assert!(matches!(
        env.preset(admin, refused, presets).await,
        Err(InvitationError::Internal(Error::PermissionsDenied))
    ));
    assert!(!exists(&env.pool, SUBJECT_EXISTS, refused.0).await);
    assert!(!exists(&env.pool, INVITEE_HAS_ROW, refused.0).await);

    // A preset for someone else is refused before anything is created.
    let stray = MemberId::generate();
    let presets = Presets {
        memberships: vec![
            env.joins(admin, Subject::Member(admin), club, Window::default())
                .await,
        ],
        ..Presets::default()
    };
    assert!(matches!(
        env.preset(admin, stray, presets).await,
        Err(InvitationError::Internal(Error::InvalidInput))
    ));
    assert!(!exists(&env.pool, SUBJECT_EXISTS, stray.0).await);
}
