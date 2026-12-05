//! `GroupService`: the group tree and its memberships.
//!
//! Every change of the tree's shape (create, move, delete) runs under
//! [`GROUP_TREE_LOCK`], so the cycle and depth checks see the tree they
//! change: a group's depth (a top-level group has depth 1) plus the height
//! of what sits under it never exceeds [`MAX_GROUP_DEPTH`].
//!
//! A maintainer (who holds a group permission, not the organization one)
//! can't add a member to a group that would gain organization permissions
//! the maintainer lacks: every permission of the organization roles granted
//! on the group or a group above it must be among the maintainer's own.

use crate::entities::db::access_rule::AccessRuleGroupEntity;
use crate::entities::db::grant::{GroupRoleGrantEntity, OrganizationRoleGrantEntity};
use crate::entities::db::group::{
    DeleteGroupById, FindGroup, GroupAncestors, GroupEntity, GroupId, GroupSubtree, InsertGroup,
    ListGroupsPage, MAX_GROUP_DEPTH, OrganizationPermissionsAboveGroup, SetGroupParent,
    SubjectsInSubtree, UpdateGroupProfile,
};
use crate::entities::db::group_membership::{
    DeleteGroupMembership, EffectiveGroups, GroupMembershipEntity, GroupMembershipRow,
    InsertGroupMembership, ListGroupMembershipsPage, MembershipGrant, MembershipGroupGrants,
    SubjectIsUndeleted, SubjectMemberships, UpdateGroupMembershipWindow,
};
use crate::entities::db::invitation::InvitationEntity;
use crate::entities::db::invitation_tree::InvitationTreeEntity;
use crate::entities::db::join_request::JoinRequestEntity;
use crate::entities::db::lock::{AdvisoryXactLock, GROUP_TREE_LOCK};
use crate::entities::db::member::{ActiveMemberNames, FindActiveMemberByUsername, MemberEntity};
use crate::entities::db::role::RolePermissionEntity;
use crate::entities::db::service_account::ServiceAccountEntity;
use crate::entities::db::subject::{SubjectEntity, SubjectId, subject_id, subject_of};
use crate::events::grant::{GrantHolder, GrantRemoved};
use crate::events::group::{
    GroupCreated, GroupDeleted, GroupMemberAdded, GroupMemberRemoved, GroupMembershipChanged,
    GroupMoved, GroupUpdated,
};
use crate::events::{EventSubject, RemovalReason};
use crate::permissions::{
    ReadGroup, ReadGroups, WriteGrants, WriteGroup, WriteGroupGrants, WriteGroupMembers,
    WriteGroups,
};
use crate::services::access::{
    Allowed, GroupObject, GroupSubjectObject, Guard, OrgOrGroup, SelfOr, SubjectObject,
    same_caller, via_organization,
};
use crate::services::authz_cache::{AuthzReport, MembershipDb, committed, rollback};
use crate::services::page::{Page, PageRequest};
use crate::services::resolver::PermissionResolver;
use crate::services::window::Window;
use crate::utils::text::{ValidDisplayName, ValidGroupDescription, ValidUsername};
use crate::utils::time::utc;
use base::Error;
use kanau::processor::Processor;
use rebac::{Caller, Organization, Subject};
use sqlx::Postgres;
use std::time::SystemTime;
use time::PrimitiveDateTime;
use wakuwaku::entity::sqlx::transaction::{
    Either, Transaction, Tx, TxEffect, TxEnd, TxFlow, TxState,
};
use wakuwaku::entity::tx_effect;
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::Proven;

/// The caller may change the group: `membership.groups.write`, or
/// `membership.group.write` there.
pub type GroupWrite = OrgOrGroup<WriteGroups, WriteGroup, GroupObject>;
/// The caller may read the group: `membership.groups.read`, or
/// `membership.group.read` there.
pub type GroupRead = OrgOrGroup<ReadGroups, ReadGroup, GroupObject>;
/// The caller may change the subject's membership in the group:
/// `membership.groups.write`, or `membership.group.members.write` there.
pub type GroupMemberWrite = OrgOrGroup<WriteGroups, WriteGroupMembers, GroupSubjectObject>;

/// Where a group goes: the top level (needs `membership.groups.write`), or
/// under a group the caller may change.
pub enum ParentGuard {
    TopLevel(Guard<Organization, Allowed<WriteGroups, Organization>>),
    Under(Guard<GroupObject, GroupWrite>),
}

impl ParentGuard {
    fn caller(&self) -> &Caller {
        match self {
            Self::TopLevel(guard) => &guard.subject().caller,
            Self::Under(guard) => &guard.subject().caller,
        }
    }

    fn parent(&self) -> Option<GroupId> {
        match self {
            Self::TopLevel(_) => None,
            Self::Under(guard) => Some(guard.subject().object.0),
        }
    }
}

/// Whose children to list: the top-level groups (needs
/// `membership.groups.read`), or those of a group the caller may read.
pub enum ReadParentGuard {
    TopLevel(Guard<Organization, Allowed<ReadGroups, Organization>>),
    Under(Guard<GroupObject, GroupRead>),
}

impl ReadParentGuard {
    fn parent(&self) -> Option<GroupId> {
        match self {
            Self::TopLevel(_) => None,
            Self::Under(guard) => Some(guard.subject().object.0),
        }
    }
}

/// A group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupView {
    pub id: GroupId,
    pub slug: String,
    pub name: String,
    pub description: String,
    /// `None` for a top-level group.
    pub parent_id: Option<GroupId>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC.
    pub updated_at: PrimitiveDateTime,
    /// Whether members may ask to join it.
    pub accepts_join_requests: bool,
}

impl From<GroupEntity> for GroupView {
    fn from(group: GroupEntity) -> Self {
        Self {
            id: group.id,
            slug: group.slug,
            name: group.name,
            description: group.description,
            parent_id: group.parent_id,
            created_at: group.created_at,
            updated_at: group.updated_at,
            accepts_join_requests: group.accepts_join_requests,
        }
    }
}

/// The names that go with a listed membership.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MembershipNames {
    pub group_slug: String,
    pub group_name: String,
    /// The subject's; `None` while an invited member hasn't picked them.
    pub username: Option<String>,
    pub display_name: Option<String>,
}

/// A direct membership.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupMembershipView {
    pub group_id: GroupId,
    pub subject: Subject,
    pub window: Window,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// Set by the listings; `None` in the replies of the writes.
    pub names: Option<MembershipNames>,
}

impl GroupMembershipView {
    fn of(membership: GroupMembershipEntity, subject: Subject) -> Self {
        Self {
            group_id: membership.group_id,
            subject,
            window: Window {
                from: membership.valid_from,
                until: membership.valid_until,
            },
            created_at: membership.created_at,
            names: None,
        }
    }
}

impl From<GroupMembershipRow> for GroupMembershipView {
    fn from(row: GroupMembershipRow) -> Self {
        Self {
            group_id: row.group_id,
            subject: subject_of(row.subject_id, row.subject_kind),
            window: Window {
                from: row.valid_from,
                until: row.valid_until,
            },
            created_at: row.created_at,
            names: Some(MembershipNames {
                group_slug: row.group_slug,
                group_name: row.group_name,
                username: row.username,
                display_name: row.display_name,
            }),
        }
    }
}

/// A subject's groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubjectGroupsView {
    /// Its direct memberships, whatever their windows.
    pub direct: Vec<GroupMembershipView>,
    /// Every group it counts as a member of now: those of its memberships
    /// open now, and every group above them.
    pub effective: Vec<GroupId>,
}

/// The group tree and its memberships.
#[derive(Clone)]
pub struct GroupService {
    db: MembershipDb,
    publisher: Publisher,
    resolver: PermissionResolver,
}

impl GroupService {
    pub const fn new(db: MembershipDb, publisher: Publisher, resolver: PermissionResolver) -> Self {
        Self {
            db,
            publisher,
            resolver,
        }
    }
}

/// Create a group at the top level or under a parent. A taken slug, or a
/// parent at the deepest level, is `InvalidInput`.
pub struct CreateGroup {
    pub parent: ParentGuard,
    pub slug: Proven<String, ValidUsername>,
    pub name: Proven<String, ValidDisplayName>,
    pub description: Proven<String, ValidGroupDescription>,
}

/// Change a group's slug, name, description, or whether it accepts join
/// requests (those that are set). A taken slug is `InvalidInput`. Turning
/// join requests off leaves the pending ones to be decided.
pub struct UpdateGroup {
    pub guard: Guard<GroupObject, GroupWrite>,
    pub slug: Option<Proven<String, ValidUsername>>,
    pub name: Option<Proven<String, ValidDisplayName>>,
    pub description: Option<Proven<String, ValidGroupDescription>>,
    pub accepts_join_requests: Option<bool>,
}

/// Move a group, with everything under it, to `to`. Both guards come from
/// the same caller. Moving it under itself or a group under it, or deeper
/// than [`MAX_GROUP_DEPTH`], is `InvalidInput`.
pub struct MoveGroup {
    pub guard: Guard<GroupObject, GroupWrite>,
    pub to: ParentGuard,
}

/// Delete a group with its memberships and the grants on it. A group with
/// child groups is `InvalidInput`.
pub struct DeleteGroup {
    pub guard: Guard<GroupObject, GroupWrite>,
}

/// One group.
pub struct GetGroup {
    pub guard: Guard<GroupObject, GroupRead>,
}

/// A page of the top-level groups, or of a group's children, newest first.
pub struct ListGroups {
    pub parent: ReadParentGuard,
    pub page: PageRequest,
}

/// A page of a group's direct memberships, whatever their windows.
/// [`Page::next`] is a subject ID.
pub struct ListGroupMembers {
    pub guard: Guard<GroupObject, GroupRead>,
    pub page: PageRequest,
}

/// Make a subject a direct member of a group within `window`. An unknown
/// or deleted subject, an existing membership or a bad window is
/// `InvalidInput`; a maintainer who lacks an organization permission the
/// group passes down is `PermissionsDenied`.
pub struct AddGroupMember {
    pub guard: Guard<GroupSubjectObject, GroupMemberWrite>,
    pub window: Window,
}

/// Replace the window of a direct membership. A bad window is
/// `InvalidInput`; a missing membership `NotFound`.
pub struct SetGroupMembershipWindow {
    pub guard: Guard<GroupSubjectObject, GroupMemberWrite>,
    pub window: Window,
}

/// End a direct membership, with the subject's group-role grants there. A
/// missing membership is `NotFound`.
pub struct RemoveGroupMember {
    pub guard: Guard<GroupSubjectObject, GroupMemberWrite>,
}

/// A subject's direct memberships and the groups it counts as a member of.
pub struct ListSubjectGroups {
    pub guard: Guard<SubjectObject, SelfOr<ReadGroups, SubjectObject>>,
}

/// The caller may look a member up to add to the group or grant a role in
/// it: `membership.groups.write` or `membership.grants.write`, or
/// `membership.group.members.write` or `membership.group.grants.write`
/// there.
pub type GroupCandidateRead = wakuwaku::proof::Or<
    OrgOrGroup<WriteGroups, WriteGroupMembers, GroupObject>,
    OrgOrGroup<WriteGrants, WriteGroupGrants, GroupObject>,
>;

/// The active member with that username, to add to the guard's group or
/// grant a role in it. Any other username (an invited, suspended or deleted
/// member's, or a contact address) is `NotFound`.
pub struct FindGroupCandidate {
    pub guard: Guard<GroupObject, GroupCandidateRead>,
    pub username: Proven<String, ValidUsername>,
}

impl Processor<CreateGroup> for GroupService {
    type Output = GroupView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: CreateGroup) -> Result<GroupView, Error> {
        let op = CreateOp {
            id: GroupId::generate(),
            slug: input.slug.subject().clone(),
            name: input.name.subject().clone(),
            description: input.description.subject().clone(),
            parent: input.parent.parent(),
        };
        let group = committed(self.db.process(Transaction(OpFlow::Start(op))).await)?;
        self.publisher
            .publish(GroupCreated {
                group_id: group.id.0,
                parent_id: group.parent_id.map(|parent| parent.0),
            })
            .await?;
        Ok(group.into())
    }
}

impl Processor<UpdateGroup> for GroupService {
    type Output = GroupView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: UpdateGroup) -> Result<GroupView, Error> {
        let group = input.guard.subject().object.0;
        let updated = self
            .db
            .process(UpdateGroupProfile {
                group,
                slug: input.slug.map(|slug| slug.subject().clone()),
                name: input.name.map(|name| name.subject().clone()),
                description: input
                    .description
                    .map(|description| description.subject().clone()),
                accepts_join_requests: input.accepts_join_requests,
                now: now()?,
            })
            .await
            .map_err(rejected)?
            .ok_or(Error::NotFound)?;
        self.publisher
            .publish(GroupUpdated { group_id: group.0 })
            .await?;
        Ok(updated.into())
    }
}

impl Processor<MoveGroup> for GroupService {
    type Output = GroupView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: MoveGroup) -> Result<GroupView, Error> {
        same_caller(&input.guard.subject().caller, input.to.caller())?;
        let op = MoveOp {
            group: input.guard.subject().object.0,
            to: input.to.parent(),
            now: now()?,
        };
        let (group, from) = committed(self.db.process(Transaction(OpFlow::Start(op))).await)?;
        self.publisher
            .publish(GroupMoved {
                group_id: group.id.0,
                from: from.map(|parent| parent.0),
                to: group.parent_id.map(|parent| parent.0),
            })
            .await?;
        Ok(group.into())
    }
}

impl Processor<DeleteGroup> for GroupService {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: DeleteGroup) -> Result<(), Error> {
        let group = input.guard.subject().object.0;
        committed(
            self.db
                .process(Transaction(OpFlow::Start(DeleteOp { group })))
                .await,
        )?;
        self.publisher
            .publish(GroupDeleted { group_id: group.0 })
            .await?;
        Ok(())
    }
}

impl Processor<GetGroup> for GroupService {
    type Output = GroupView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: GetGroup) -> Result<GroupView, Error> {
        let group = input.guard.subject().object.0;
        let group = self
            .db
            .process(FindGroup { group })
            .await?
            .ok_or(Error::NotFound)?;
        Ok(group.into())
    }
}

impl Processor<ListGroups> for GroupService {
    type Output = Page<GroupView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ListGroups) -> Result<Page<GroupView>, Error> {
        let rows = self
            .db
            .process(ListGroupsPage {
                parent: input.parent.parent(),
                before: input.page.after.map(GroupId),
                limit: input.page.limit(),
            })
            .await?;
        Ok(Page::from_rows(&input.page, rows, |group| group.id.0).map(GroupView::from))
    }
}

impl Processor<ListGroupMembers> for GroupService {
    type Output = Page<GroupMembershipView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ListGroupMembers) -> Result<Page<GroupMembershipView>, Error> {
        let rows = self
            .db
            .process(ListGroupMembershipsPage {
                group: input.guard.subject().object.0,
                before: input.page.after.map(SubjectId),
                limit: input.page.limit(),
            })
            .await?;
        Ok(Page::from_rows(&input.page, rows, |row| row.subject_id.0)
            .map(GroupMembershipView::from))
    }
}

impl Processor<AddGroupMember> for GroupService {
    type Output = GroupMembershipView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: AddGroupMember) -> Result<GroupMembershipView, Error> {
        let now_at = SystemTime::now();
        let now = utc(now_at).ok_or_else(time_out_of_range)?;
        input.window.validate(now)?;
        let action = input.guard.subject();
        let GroupSubjectObject { group, subject } = action.object;
        // A maintainer may only pass down organization permissions it holds.
        let held = if via_organization(&input.guard) {
            None
        } else {
            let authz = self.resolver.authz(action.caller.subject(), now_at).await?;
            Some(authz.organization)
        };
        let op = AddMemberOp {
            group,
            subject,
            window: input.window,
            held,
            now,
        };
        let membership = committed(self.db.process(Transaction(OpFlow::Start(op))).await)?;
        self.publisher
            .publish(GroupMemberAdded {
                group_id: group.0,
                subject: subject.into(),
                valid_from_ms: input.window.from_ms(),
                valid_until_ms: input.window.until_ms(),
            })
            .await?;
        Ok(GroupMembershipView::of(membership, subject))
    }
}

impl Processor<SetGroupMembershipWindow> for GroupService {
    type Output = GroupMembershipView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: SetGroupMembershipWindow) -> Result<GroupMembershipView, Error> {
        input.window.validate(now()?)?;
        let GroupSubjectObject { group, subject } = input.guard.subject().object;
        let op = SetWindowOp {
            group,
            subject: subject_id(subject),
            window: input.window,
        };
        let membership = committed(self.db.process(Transaction(OpFlow::Start(op))).await)?;
        self.publisher
            .publish(GroupMembershipChanged {
                group_id: group.0,
                subject: subject.into(),
                valid_from_ms: input.window.from_ms(),
                valid_until_ms: input.window.until_ms(),
            })
            .await?;
        Ok(GroupMembershipView::of(membership, subject))
    }
}

impl Processor<RemoveGroupMember> for GroupService {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: RemoveGroupMember) -> Result<(), Error> {
        let GroupSubjectObject { group, subject } = input.guard.subject().object;
        let op = RemoveMemberOp {
            group,
            subject: subject_id(subject),
        };
        let grants = committed(self.db.process(Transaction(OpFlow::Start(op))).await)?;
        let event_subject = EventSubject::from(subject);
        self.publisher
            .publish_batch(grants.into_iter().map(|grant| GrantRemoved {
                grant_id: grant.id,
                role_id: grant.role_id.0,
                holder: GrantHolder::GroupSubject {
                    group: group.0,
                    subject: event_subject,
                },
                reason: RemovalReason::Revoked,
            }))
            .await?;
        self.publisher
            .publish(GroupMemberRemoved {
                group_id: group.0,
                subject: event_subject,
                reason: RemovalReason::Removed,
            })
            .await?;
        Ok(())
    }
}

impl Processor<ListSubjectGroups> for GroupService {
    type Output = SubjectGroupsView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ListSubjectGroups) -> Result<SubjectGroupsView, Error> {
        let subject = input.guard.subject().object.0;
        let id = subject_id(subject);
        let direct = self
            .db
            .process(SubjectMemberships { subject: id })
            .await?
            .into_iter()
            .map(GroupMembershipView::from)
            .collect();
        let effective = self
            .db
            .process(EffectiveGroups {
                subject: id,
                now: now()?,
            })
            .await?
            .into_iter()
            .map(|group| group.group_id)
            .collect();
        Ok(SubjectGroupsView { direct, effective })
    }
}

impl Processor<FindGroupCandidate> for GroupService {
    type Output = ActiveMemberNames;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: FindGroupCandidate) -> Result<ActiveMemberNames, Error> {
        self.db
            .process(FindActiveMemberByUsername {
                username: input.username.subject().clone(),
            })
            .await?
            .ok_or(Error::NotFound)
    }
}

fn time_out_of_range() -> Error {
    Error::Io(anyhow::anyhow!("the system time is out of range"))
}

/// Now, in UTC.
fn now() -> Result<PrimitiveDateTime, Error> {
    utc(SystemTime::now()).ok_or_else(time_out_of_range)
}

/// A taken slug, an existing membership, or a row a constraint refuses is
/// the caller's mistake, not a database failure.
fn rejected(error: sqlx::Error) -> Error {
    match &error {
        sqlx::Error::Database(db)
            if db.is_unique_violation()
                || db.is_foreign_key_violation()
                || db.is_check_violation() =>
        {
            Error::InvalidInput
        }
        _ => Error::Database(error),
    }
}

/// One operation of this service as the body of a transaction flow
/// ([`OpFlow`]): it runs its queries on `tx` in sequence and returns the
/// transaction with its output and what it changed, or the first error
/// (the flow then rolls back).
trait FlowOp: Send + Sized {
    type Capability: TxEffect;
    type Output: Send;

    fn run(self, tx: Tx<'_, OpFlow<Self>>) -> impl Future<Output = OpRun<'_, Self>> + Send;
}

/// What a [`FlowOp`] gives back: the transaction, with its output and
/// report or its error.
type OpRun<'c, O> = (
    Tx<'c, OpFlow<O>>,
    Result<(<O as FlowOp>::Output, AuthzReport), Error>,
);

/// The transaction flow of a [`FlowOp`]: one step, then commit or roll back.
enum OpFlow<O: FlowOp> {
    Start(O),
    End(TxEnd<OpFlow<O>>),
}

impl<O: FlowOp> From<TxEnd<Self>> for OpFlow<O> {
    fn from(end: TxEnd<Self>) -> Self {
        Self::End(end)
    }
}

impl<O: FlowOp> TxFlow for OpFlow<O> {
    type Capability = O::Capability;
    type Database = Postgres;
    type Commit = O::Output;
    type Abort = Error;
    type Report = AuthzReport;

    async fn step(tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let op = match state {
            Self::Start(op) => op,
            end @ Self::End(_) => return tx.end(end).await,
        };
        let (tx, result) = op.run(tx).await;
        let end = match result {
            Ok((output, report)) => TxEnd::Commit { output, report },
            Err(error) => rollback(error),
        };
        tx.end(Self::End(end)).await
    }

    fn finished(self) -> Either<Self, TxEnd<Self>> {
        match self {
            Self::End(end) => Either::Right(end),
            state => Either::Left(state),
        }
    }
}

/// Run `$query` on the mutable `$tx`; on error, return it (mapped by `$map`,
/// `Error::from` by default) from the enclosing [`FlowOp::run`].
macro_rules! tx_run {
    ($tx:ident, $query:expr) => {
        tx_run!($tx, $query, Error::from)
    };
    ($tx:ident, $query:expr, $map:expr) => {{
        let (next, result) = $tx.run($query).await;
        $tx = next;
        match result {
            Ok(value) => value,
            Err(error) => return ($tx, Err($map(error))),
        }
    }};
}

/// Return `$error` from the enclosing [`FlowOp::run`] with the mutable
/// `$tx`.
macro_rules! fail {
    ($tx:ident, $error:expr) => {
        return ($tx, Err($error))
    };
}

struct CreateOp {
    id: GroupId,
    slug: String,
    name: String,
    description: String,
    parent: Option<GroupId>,
}

tx_effect! {
    enum CreateEffect { write GroupEntity }
}

impl FlowOp for CreateOp {
    type Capability = CreateEffect;
    type Output = GroupEntity;

    async fn run(self, mut tx: Tx<'_, OpFlow<Self>>) -> OpRun<'_, Self> {
        tx_run!(tx, AdvisoryXactLock(GROUP_TREE_LOCK));
        if let Some(parent) = self.parent {
            let depth = tx_run!(tx, GroupAncestors { group: parent }).len();
            if depth == 0 {
                fail!(tx, Error::NotFound);
            }
            if depth >= MAX_GROUP_DEPTH {
                fail!(tx, Error::InvalidInput);
            }
        }
        let group = tx_run!(
            tx,
            InsertGroup {
                id: self.id,
                slug: self.slug,
                name: self.name,
                description: self.description,
                parent: self.parent,
            },
            rejected
        );
        let report = AuthzReport {
            subjects: Vec::new(),
            groups: vec![self.id],
            resources: Vec::new(),
        };
        (tx, Ok((group, report)))
    }
}

struct MoveOp {
    group: GroupId,
    to: Option<GroupId>,
    now: PrimitiveDateTime,
}

tx_effect! {
    enum MoveEffect { write GroupEntity, read GroupMembershipEntity }
}

impl FlowOp for MoveOp {
    type Capability = MoveEffect;
    /// The moved group, and its old parent.
    type Output = (GroupEntity, Option<GroupId>);

    async fn run(self, mut tx: Tx<'_, OpFlow<Self>>) -> OpRun<'_, Self> {
        tx_run!(tx, AdvisoryXactLock(GROUP_TREE_LOCK));
        let Some(subtree) = tx_run!(tx, GroupSubtree { group: self.group }) else {
            fail!(tx, Error::NotFound);
        };
        let depth = match self.to {
            Some(parent) => {
                if subtree.groups.contains(&parent) {
                    fail!(tx, Error::InvalidInput);
                }
                let depth = tx_run!(tx, GroupAncestors { group: parent }).len();
                if depth == 0 {
                    fail!(tx, Error::NotFound);
                }
                depth
            }
            None => 0,
        };
        if depth.saturating_add(subtree.height) > MAX_GROUP_DEPTH {
            fail!(tx, Error::InvalidInput);
        }
        let Some(before) = tx_run!(tx, FindGroup { group: self.group }) else {
            fail!(tx, Error::NotFound);
        };
        let Some(moved) = tx_run!(
            tx,
            SetGroupParent {
                group: self.group,
                parent: self.to,
                now: self.now,
            }
        ) else {
            fail!(tx, Error::NotFound);
        };
        let subjects = tx_run!(tx, SubjectsInSubtree { group: self.group });
        let report = AuthzReport {
            subjects,
            groups: subtree.groups,
            resources: Vec::new(),
        };
        (tx, Ok(((moved, before.parent_id), report)))
    }
}

struct DeleteOp {
    group: GroupId,
}

tx_effect! {
    enum DeleteEffect {
        write GroupEntity,
        write GroupMembershipEntity,
        write GroupRoleGrantEntity,
        write OrganizationRoleGrantEntity,
        write InvitationEntity,
        write InvitationTreeEntity,
        write AccessRuleGroupEntity,
        write JoinRequestEntity,
    }
}

impl FlowOp for DeleteOp {
    type Capability = DeleteEffect;
    type Output = ();

    async fn run(self, mut tx: Tx<'_, OpFlow<Self>>) -> OpRun<'_, Self> {
        tx_run!(tx, AdvisoryXactLock(GROUP_TREE_LOCK));
        // Child groups block the delete, so the subtree is the group alone.
        let subjects = tx_run!(tx, SubjectsInSubtree { group: self.group });
        if !tx_run!(tx, DeleteGroupById { group: self.group }, rejected) {
            fail!(tx, Error::NotFound);
        }
        let report = AuthzReport {
            subjects,
            groups: vec![self.group],
            resources: Vec::new(),
        };
        (tx, Ok(((), report)))
    }
}

struct AddMemberOp {
    group: GroupId,
    subject: Subject,
    window: Window,
    /// The caller's organization permissions when it acts as a maintainer:
    /// those the group passes down must be among them.
    held: Option<Vec<String>>,
    now: PrimitiveDateTime,
}

tx_effect! {
    enum AddMemberEffect {
        write GroupMembershipEntity,
        read GroupEntity,
        read SubjectEntity,
        read MemberEntity,
        read ServiceAccountEntity,
        read OrganizationRoleGrantEntity,
        read RolePermissionEntity,
    }
}

impl FlowOp for AddMemberOp {
    type Capability = AddMemberEffect;
    type Output = GroupMembershipEntity;

    async fn run(self, mut tx: Tx<'_, OpFlow<Self>>) -> OpRun<'_, Self> {
        if !tx_run!(
            tx,
            SubjectIsUndeleted {
                subject: self.subject
            }
        ) {
            fail!(tx, Error::InvalidInput);
        }
        if let Some(held) = &self.held {
            let passed_down = tx_run!(
                tx,
                OrganizationPermissionsAboveGroup {
                    group: self.group,
                    now: self.now,
                }
            );
            if passed_down
                .iter()
                .any(|permission| !held.contains(permission))
            {
                fail!(tx, Error::PermissionsDenied);
            }
        }
        let id = subject_id(self.subject);
        let membership = tx_run!(
            tx,
            InsertGroupMembership {
                group: self.group,
                subject: id,
                valid_from: self.window.from,
                valid_until: self.window.until,
            },
            rejected
        );
        (tx, Ok((membership, AuthzReport::subject(id))))
    }
}

struct SetWindowOp {
    group: GroupId,
    subject: SubjectId,
    window: Window,
}

tx_effect! {
    enum SetWindowEffect { write GroupMembershipEntity }
}

impl FlowOp for SetWindowOp {
    type Capability = SetWindowEffect;
    type Output = GroupMembershipEntity;

    async fn run(self, mut tx: Tx<'_, OpFlow<Self>>) -> OpRun<'_, Self> {
        let Some(membership) = tx_run!(
            tx,
            UpdateGroupMembershipWindow {
                group: self.group,
                subject: self.subject,
                valid_from: self.window.from,
                valid_until: self.window.until,
            },
            rejected
        ) else {
            fail!(tx, Error::NotFound);
        };
        (tx, Ok((membership, AuthzReport::subject(self.subject))))
    }
}

struct RemoveMemberOp {
    group: GroupId,
    subject: SubjectId,
}

tx_effect! {
    enum RemoveMemberEffect { write GroupMembershipEntity, write GroupRoleGrantEntity }
}

impl FlowOp for RemoveMemberOp {
    type Capability = RemoveMemberEffect;
    /// The group-role grants removed with the membership.
    type Output = Vec<MembershipGrant>;

    async fn run(self, mut tx: Tx<'_, OpFlow<Self>>) -> OpRun<'_, Self> {
        let grants = tx_run!(
            tx,
            MembershipGroupGrants {
                group: self.group,
                subject: self.subject,
            }
        );
        if !tx_run!(
            tx,
            DeleteGroupMembership {
                group: self.group,
                subject: self.subject,
            }
        ) {
            fail!(tx, Error::NotFound);
        }
        (tx, Ok((grants, AuthzReport::subject(self.subject))))
    }
}
