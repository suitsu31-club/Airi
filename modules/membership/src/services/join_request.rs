//! `JoinRequestService`: members asking to become direct members of groups
//! that accept it.
//!
//! A group accepts requests while its `accepts_join_requests` is on
//! (`UpdateGroup`). An active member sees those groups
//! ([`ListJoinableGroups`]) and asks to join one ([`SubmitJoinRequest`]),
//! at most once at a time per group and at most `max_submissions` times per
//! `find_time_secs` ([`JoinRequestConfig`]). Whoever may add a member to the
//! group (`GroupMemberWrite`) approves it, which adds the membership as
//! `AddGroupMember` does, maintainer rule included, or rejects it. A
//! request nobody decides expires after `expire_after_days`
//! ([`ExpireJoinRequestsJob`](crate::hooks::join_request::ExpireJoinRequestsJob)).
//!
//! It publishes [`JoinRequestSubmitted`] and [`JoinRequestDecided`];
//! `notification` tells the approvers and the member.

use crate::config::JoinRequestConfig;
use crate::entities::db::grant::OrganizationRoleGrantEntity;
use crate::entities::db::group::{
    FindGroup, GroupEntity, GroupId, ListJoinableGroupsPage, OrganizationPermissionsAboveGroup,
};
use crate::entities::db::group_membership::{
    FindGroupMembership, GroupMembershipEntity, InsertGroupMembership, SubjectIsUndeleted,
};
use crate::entities::db::join_request::{
    DecidePendingJoinRequest, FindJoinRequest, InsertJoinRequest, JoinRequestEntity,
    JoinRequestRow, ListGroupJoinRequestsPage, ListMemberJoinRequestsPage, LockPendingJoinRequest,
};
use crate::entities::db::member::{MemberEntity, MemberId};
use crate::entities::db::role::RolePermissionEntity;
use crate::entities::db::service_account::ServiceAccountEntity;
use crate::entities::db::subject::{SubjectEntity, SubjectId, subject_id, subject_of};
use crate::entities::redis::join_request::submission_bucket;
use crate::events::EventSubject;
use crate::events::group::{
    GroupMemberAdded, JoinRequestDecided, JoinRequestOutcome, JoinRequestSubmitted,
};
use crate::permissions::{ReadGroups, WriteGroupMembers, WriteGroups};
use crate::services::access::{
    GroupObject, GroupSubjectObject, Guard, MemberObject, OrgOrGroup, SelfOr, via_organization,
};
use crate::services::authz_cache::{AuthzReport, MembershipDb, committed};
use crate::services::group::{GroupMemberWrite, GroupView};
use crate::services::member::{bail, now_utc, try_run};
use crate::services::page::{Page, PageRequest};
use crate::services::resolver::PermissionResolver;
use crate::services::window::Window;
use crate::utils::time::unix_ms;
use anyhow::anyhow;
use base::Error;
use base::entities::redis::RedisDb;
use base::rpc::resource_exhausted;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use rebac::{IsSelf, Subject};
use sqlx::Postgres;
use std::time::{Duration, SystemTime};
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::ReadWrite;
use wakuwaku::entity::redis::collection::token_bucket_limiter::Admission;
use wakuwaku::entity::sqlx::transaction::{Either, Transaction, Tx, TxEnd, TxFlow, TxState};
use wakuwaku::entity::tx_effect;
use wakuwaku::iggy::Publisher;

pub use crate::entities::db::join_request::JoinRequestState;

/// The caller acts as the member it is. Proven only for a member caller,
/// which the authentication path mints for an active member only.
pub type MemberSelf = Guard<MemberObject, IsSelf<PermissionResolver>>;
/// The caller may see and reject the group's requests:
/// `membership.groups.write`, or `membership.group.members.write` there.
pub type ReviewJoinRequests = OrgOrGroup<WriteGroups, WriteGroupMembers, GroupObject>;

/// Join requests.
#[derive(Clone)]
pub struct JoinRequestService {
    db: MembershipDb,
    redis: RedisDb<ReadWrite>,
    publisher: Publisher,
    config: ConfigLoader,
    resolver: PermissionResolver,
}

impl JoinRequestService {
    pub const fn new(
        db: MembershipDb,
        redis: RedisDb<ReadWrite>,
        publisher: Publisher,
        config: ConfigLoader,
        resolver: PermissionResolver,
    ) -> Self {
        Self {
            db,
            redis,
            publisher,
            config,
            resolver,
        }
    }
}

/// Why a submission was refused.
#[derive(Debug, thiserror::Error)]
pub enum JoinRequestError {
    /// The member is out of submissions. `retry_after` is `None` when
    /// waiting won't help.
    #[error("too many join requests from this member")]
    RateLimited { retry_after: Option<Duration> },
    #[error(transparent)]
    Internal(#[from] Error),
}

impl From<sqlx::Error> for JoinRequestError {
    fn from(error: sqlx::Error) -> Self {
        Self::Internal(error.into())
    }
}

impl From<redis::RedisError> for JoinRequestError {
    fn from(error: redis::RedisError) -> Self {
        Self::Internal(error.into())
    }
}

impl From<wakuwaku::iggy::error::Error> for JoinRequestError {
    fn from(error: wakuwaku::iggy::error::Error) -> Self {
        Self::Internal(error.into())
    }
}

impl From<JoinRequestError> for tonic::Status {
    fn from(error: JoinRequestError) -> Self {
        match error {
            JoinRequestError::RateLimited { retry_after } => {
                resource_exhausted("too many join requests", retry_after)
            }
            JoinRequestError::Internal(error) => error.into(),
        }
    }
}

/// A join request, as members and approvers see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinRequestView {
    pub id: Uuid,
    pub group_id: GroupId,
    pub group_name: String,
    /// The member asking to join.
    pub member_id: MemberId,
    pub username: Option<String>,
    pub display_name: Option<String>,
    pub state: JoinRequestState,
    /// UTC; a pending request can't be decided from then on.
    pub expires_at: PrimitiveDateTime,
    /// Who approved or rejected it; `None` otherwise, and once purged.
    pub decided_by: Option<Subject>,
    /// UTC; when it stopped being pending.
    pub closed_at: Option<PrimitiveDateTime>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
}

impl From<JoinRequestRow> for JoinRequestView {
    fn from(row: JoinRequestRow) -> Self {
        Self {
            id: row.id,
            group_id: row.group_id,
            group_name: row.group_name,
            member_id: row.member_id,
            username: row.username,
            display_name: row.display_name,
            state: row.state,
            expires_at: row.expires_at,
            decided_by: row
                .decided_by
                .zip(row.decided_by_kind)
                .map(|(id, kind)| subject_of(id, kind)),
            closed_at: row.closed_at,
            created_at: row.created_at,
        }
    }
}

/// A page of the groups that accept join requests, newest first.
#[derive(Debug)]
pub struct ListJoinableGroups {
    pub guard: MemberSelf,
    pub page: PageRequest,
}

/// Ask to join `group` as the guard's member. A group that doesn't exist or
/// doesn't accept requests is `NotFound`; a member that is a direct member
/// of the group already, or has a pending request for it, `InvalidInput`;
/// [`JoinRequestError::RateLimited`] once the member is out of
/// submissions.
#[derive(Debug)]
pub struct SubmitJoinRequest {
    pub guard: MemberSelf,
    pub group: GroupId,
}

/// A page of a member's requests in every state, newest first.
#[derive(Debug)]
pub struct ListMemberJoinRequests {
    pub guard: Guard<MemberObject, SelfOr<ReadGroups, MemberObject>>,
    pub page: PageRequest,
}

/// A page of a group's pending requests that can still be decided, newest
/// first.
#[derive(Debug)]
pub struct ListGroupJoinRequests {
    pub guard: Guard<GroupObject, ReviewJoinRequests>,
    pub page: PageRequest,
}

/// Approve the guard's member's pending request to join the guard's group:
/// it becomes a direct member within `window` (it stays as it is if it is
/// one already). No pending request that can still be decided is
/// `NotFound`, and so is a guard on a service account; a deleted member or
/// a bad window `InvalidInput`; a maintainer who lacks an organization
/// permission the group passes down `PermissionsDenied`, as
/// `AddGroupMember` decides.
#[derive(Debug)]
pub struct ApproveJoinRequest {
    pub guard: Guard<GroupSubjectObject, GroupMemberWrite>,
    pub window: Window,
}

/// Reject `member`'s pending request to join the guard's group. No pending
/// request that can still be decided is `NotFound`.
#[derive(Debug)]
pub struct RejectJoinRequest {
    pub guard: Guard<GroupObject, ReviewJoinRequests>,
    pub member: MemberId,
}

/// An unknown group or member is `NotFound`; a pending request already
/// `InvalidInput`.
fn insert_refused(error: sqlx::Error) -> Error {
    match &error {
        sqlx::Error::Database(db) if db.is_unique_violation() => Error::InvalidInput,
        sqlx::Error::Database(db) if db.is_foreign_key_violation() => Error::NotFound,
        _ => Error::Database(error),
    }
}

impl JoinRequestService {
    /// Take one submission from `member`.
    async fn admit(
        &self,
        member: MemberId,
        config: &JoinRequestConfig,
    ) -> Result<(), JoinRequestError> {
        let bucket = submission_bucket(config.max_submissions, config.find_time_secs);
        match self
            .redis
            .process(bucket.acquire(member.0.to_string().as_str(), 1))
            .await?
        {
            Admission::Allowed { .. } => Ok(()),
            Admission::Denied { retry_after } => Err(JoinRequestError::RateLimited { retry_after }),
        }
    }

    /// The request `id`; `NotFound` if it is gone.
    async fn find(&self, id: Uuid) -> Result<JoinRequestView, Error> {
        self.db
            .process(FindJoinRequest { id })
            .await?
            .map(JoinRequestView::from)
            .ok_or(Error::NotFound)
    }

    /// Announce that `request` closed with `outcome`.
    async fn decided(
        &self,
        request: &JoinRequestView,
        outcome: JoinRequestOutcome,
    ) -> Result<(), Error> {
        self.publisher
            .publish(JoinRequestDecided {
                request_id: request.id,
                group_id: request.group_id.0,
                group_name: request.group_name.clone(),
                member_id: request.member_id.0,
                outcome,
            })
            .await?;
        Ok(())
    }

    async fn submit(&self, input: SubmitJoinRequest) -> Result<JoinRequestView, JoinRequestError> {
        let member = input.guard.subject().object.0;
        let config = self
            .config
            .process(LoadConfig::<JoinRequestConfig>::new())
            .await?;
        self.admit(member, &config).await?;
        let group = self
            .db
            .process(FindGroup { group: input.group })
            .await?
            .filter(|group| group.accepts_join_requests)
            .ok_or(Error::NotFound)?;
        let membership = self
            .db
            .process(FindGroupMembership {
                group: group.id,
                subject: SubjectId(member.0),
            })
            .await?;
        if membership.is_some() {
            return Err(Error::InvalidInput.into());
        }
        let expires_at = now_utc()?
            .checked_add(time::Duration::days(i64::from(
                config.expire_after_days.max(1),
            )))
            .ok_or_else(|| Error::Io(anyhow!("the expiry is out of range")))?;
        let id = Uuid::now_v7();
        self.db
            .process(InsertJoinRequest {
                id,
                group: group.id,
                member,
                expires_at,
            })
            .await
            .map_err(insert_refused)?;
        let request = self.find(id).await?;
        self.publisher
            .publish(JoinRequestSubmitted {
                request_id: id,
                group_id: group.id.0,
                group_name: request.group_name.clone(),
                member_id: member.0,
                member_name: request.display_name.clone(),
                expires_at_ms: unix_ms(expires_at),
            })
            .await?;
        Ok(request)
    }
}

impl Processor<ListJoinableGroups> for JoinRequestService {
    type Output = Page<GroupView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ListJoinableGroups) -> Result<Page<GroupView>, Error> {
        let rows = self
            .db
            .process(ListJoinableGroupsPage {
                before: input.page.after.map(GroupId),
                limit: input.page.limit(),
            })
            .await?;
        Ok(Page::from_rows(&input.page, rows, |group| group.id.0).map(GroupView::from))
    }
}

impl Processor<SubmitJoinRequest> for JoinRequestService {
    type Output = JoinRequestView;
    type Error = JoinRequestError;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: SubmitJoinRequest) -> Result<JoinRequestView, JoinRequestError> {
        self.submit(input).await
    }
}

impl Processor<ListMemberJoinRequests> for JoinRequestService {
    type Output = Page<JoinRequestView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ListMemberJoinRequests) -> Result<Page<JoinRequestView>, Error> {
        let rows = self
            .db
            .process(ListMemberJoinRequestsPage {
                member: input.guard.subject().object.0,
                before: input.page.after,
                limit: input.page.limit(),
            })
            .await?;
        Ok(Page::from_rows(&input.page, rows, |row| row.id).map(JoinRequestView::from))
    }
}

impl Processor<ListGroupJoinRequests> for JoinRequestService {
    type Output = Page<JoinRequestView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ListGroupJoinRequests) -> Result<Page<JoinRequestView>, Error> {
        let rows = self
            .db
            .process(ListGroupJoinRequestsPage {
                group: input.guard.subject().object.0,
                now: now_utc()?,
                before: input.page.after,
                limit: input.page.limit(),
            })
            .await?;
        Ok(Page::from_rows(&input.page, rows, |row| row.id).map(JoinRequestView::from))
    }
}

impl Processor<ApproveJoinRequest> for JoinRequestService {
    type Output = JoinRequestView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ApproveJoinRequest) -> Result<JoinRequestView, Error> {
        let now = now_utc()?;
        input.window.validate(now)?;
        let action = input.guard.subject();
        let GroupSubjectObject { group, subject } = action.object;
        let Subject::Member(member) = subject else {
            return Err(Error::NotFound);
        };
        let caller = action.caller.subject();
        // A maintainer may only pass down organization permissions it holds.
        let held = if via_organization(&input.guard) {
            None
        } else {
            Some(
                self.resolver
                    .authz(caller, SystemTime::now())
                    .await?
                    .organization,
            )
        };
        let approval = Approval {
            group,
            member: MemberId(member),
            decided_by: subject_id(caller),
            window: input.window,
            held,
            now,
        };
        let (id, added) = committed(
            self.db
                .process(Transaction(ApproveFlow::Start(approval)))
                .await,
        )?;
        let request = self.find(id).await?;
        if added {
            self.publisher
                .publish(GroupMemberAdded {
                    group_id: group.0,
                    subject: EventSubject::Member(member),
                    valid_from_ms: input.window.from_ms(),
                    valid_until_ms: input.window.until_ms(),
                })
                .await?;
        }
        self.decided(&request, JoinRequestOutcome::Approved).await?;
        Ok(request)
    }
}

impl Processor<RejectJoinRequest> for JoinRequestService {
    type Output = JoinRequestView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: RejectJoinRequest) -> Result<JoinRequestView, Error> {
        let action = input.guard.subject();
        let id = self
            .db
            .process(DecidePendingJoinRequest {
                group: action.object.0,
                member: input.member,
                state: JoinRequestState::Rejected,
                decided_by: subject_id(action.caller.subject()),
                now: now_utc()?,
            })
            .await?
            .ok_or(Error::NotFound)?;
        let request = self.find(id).await?;
        self.decided(&request, JoinRequestOutcome::Rejected).await?;
        Ok(request)
    }
}

/// A request to approve.
struct Approval {
    group: GroupId,
    member: MemberId,
    decided_by: SubjectId,
    window: Window,
    /// The approver's organization permissions when it acts as a
    /// maintainer: those the group passes down must be among them.
    held: Option<Vec<String>>,
    /// UTC.
    now: PrimitiveDateTime,
}

enum ApproveFlow {
    Start(Approval),
    End(TxEnd<ApproveFlow>),
}

tx_effect! {
    enum ApproveEffect {
        write JoinRequestEntity,
        write GroupMembershipEntity,
        read GroupEntity,
        read OrganizationRoleGrantEntity,
        read RolePermissionEntity,
        read SubjectEntity,
        read MemberEntity,
        read ServiceAccountEntity,
    }
}

impl From<TxEnd<ApproveFlow>> for ApproveFlow {
    fn from(end: TxEnd<ApproveFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for ApproveFlow {
    type Capability = ApproveEffect;
    type Database = Postgres;
    /// The request, and whether the membership was added.
    type Commit = (Uuid, bool);
    type Abort = Error;
    type Report = AuthzReport;

    async fn step(mut tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let approval = match state {
            Self::Start(approval) => approval,
            end @ Self::End(_) => return tx.end(end).await,
        };
        let Approval {
            group,
            member,
            decided_by,
            window,
            held,
            now,
        } = approval;
        // Locked first: a concurrent decision waits, then finds it closed.
        let Some(id) = try_run!(tx, LockPendingJoinRequest { group, member, now }) else {
            bail!(tx, Error::NotFound);
        };
        if let Some(held) = &held {
            let passed_down = try_run!(tx, OrganizationPermissionsAboveGroup { group, now });
            if passed_down
                .iter()
                .any(|permission| !held.contains(permission))
            {
                bail!(tx, Error::PermissionsDenied);
            }
        }
        if !try_run!(
            tx,
            SubjectIsUndeleted {
                subject: Subject::Member(member.0)
            }
        ) {
            bail!(tx, Error::InvalidInput);
        }
        let subject = SubjectId(member.0);
        let added = if try_run!(tx, FindGroupMembership { group, subject }).is_none() {
            try_run!(
                tx,
                InsertGroupMembership {
                    group,
                    subject,
                    valid_from: window.from,
                    valid_until: window.until,
                }
            );
            true
        } else {
            false
        };
        if try_run!(
            tx,
            DecidePendingJoinRequest {
                group,
                member,
                state: JoinRequestState::Approved,
                decided_by,
                now,
            }
        )
        .is_none()
        {
            bail!(tx, Error::NotFound);
        }
        let report = if added {
            AuthzReport::subject(subject)
        } else {
            AuthzReport::default()
        };
        let end = TxEnd::Commit {
            output: (id, added),
            report,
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
