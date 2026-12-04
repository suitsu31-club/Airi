//! The `membership.join_request` table: members asking to become direct
//! members of groups that accept it.

use crate::entities::db::grant::{GroupRoleGrantEntity, OrganizationRoleGrantEntity};
use crate::entities::db::group::{GroupEntity, GroupId};
use crate::entities::db::group_membership::GroupMembershipEntity;
use crate::entities::db::member::{MemberEntity, MemberId};
use crate::entities::db::role::RolePermissionEntity;
use crate::entities::db::subject::{SubjectEntity, SubjectId, SubjectKind};
use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::postgres::{PgArgumentBuffer, PgTypeInfo, PgValueRef};
use sqlx::{Decode, Encode, PgConnection, Postgres, Type};
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// Where a join request is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinRequestState {
    /// Waiting for an approver, until it expires.
    Pending,
    /// An approver let the member in.
    Approved,
    /// An approver turned it down.
    Rejected,
    /// Nobody decided before it expired.
    Expired,
}

impl JoinRequestState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Expired => "expired",
        }
    }
}

impl Type<Postgres> for JoinRequestState {
    fn type_info() -> PgTypeInfo {
        <&str as Type<Postgres>>::type_info()
    }

    fn compatible(ty: &PgTypeInfo) -> bool {
        <&str as Type<Postgres>>::compatible(ty)
    }
}

impl Encode<'_, Postgres> for JoinRequestState {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        <&str as Encode<Postgres>>::encode(self.as_str(), buf)
    }
}

impl<'r> Decode<'r, Postgres> for JoinRequestState {
    fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
        match <&str as Decode<Postgres>>::decode(value)? {
            "pending" => Ok(Self::Pending),
            "approved" => Ok(Self::Approved),
            "rejected" => Ok(Self::Rejected),
            "expired" => Ok(Self::Expired),
            other => Err(format!("unknown join request state {other:?}").into()),
        }
    }
}

/// A row of `membership.join_request`.
///
/// `closed_at` is set exactly when the request isn't
/// [`Pending`](JoinRequestState::Pending); `decided_by` only on an
/// [`Approved`](JoinRequestState::Approved) or
/// [`Rejected`](JoinRequestState::Rejected) one. A member has at most one
/// pending request per group. Deleting the group or purging the member
/// deletes it.
#[derive(Debug, Clone)]
pub struct JoinRequestEntity {
    pub id: Uuid,
    pub group_id: GroupId,
    pub member_id: MemberId,
    pub state: JoinRequestState,
    /// UTC; a pending request can't be decided from then on.
    pub expires_at: PrimitiveDateTime,
    /// Who approved or rejected it; `None` once that subject is purged.
    pub decided_by: Option<SubjectId>,
    /// UTC; when it stopped being pending.
    pub closed_at: Option<PrimitiveDateTime>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
}

impl Entity for JoinRequestEntity {}

/// A join request with what its readers show beside it: the group's name,
/// the member's names, and the kind of the subject who decided.
#[derive(Debug, Clone)]
pub struct JoinRequestRow {
    pub id: Uuid,
    pub group_id: GroupId,
    pub group_name: String,
    pub member_id: MemberId,
    pub username: Option<String>,
    pub display_name: Option<String>,
    pub state: JoinRequestState,
    /// UTC.
    pub expires_at: PrimitiveDateTime,
    pub decided_by: Option<SubjectId>,
    /// Set with `decided_by`.
    pub decided_by_kind: Option<SubjectKind>,
    /// UTC.
    pub closed_at: Option<PrimitiveDateTime>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
}

/// Add a pending request of `member` to join `group`. A pending request of
/// the member for the group already is a unique violation; an unknown
/// group or member a foreign key violation.
#[derive(Debug)]
pub struct InsertJoinRequest {
    pub id: Uuid,
    pub group: GroupId,
    pub member: MemberId,
    /// UTC.
    pub expires_at: PrimitiveDateTime,
}

impl Query for InsertJoinRequest {
    type Effect = Write<JoinRequestEntity>;
}

impl Execute<PgSource> for InsertJoinRequest {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query!(
            r#"INSERT INTO "membership"."join_request" ("id", "group_id", "member_id", "expires_at")
            VALUES ($1, $2, $3, $4)"#,
            self.id,
            self.group as GroupId,
            self.member as MemberId,
            self.expires_at,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

/// The request `id`, with what its readers show beside it.
#[derive(Debug)]
pub struct FindJoinRequest {
    pub id: Uuid,
}

impl Query for FindJoinRequest {
    type Effect = (
        Read<JoinRequestEntity>,
        Read<GroupEntity>,
        Read<MemberEntity>,
        Read<SubjectEntity>,
    );
}

impl Execute<PgSource> for FindJoinRequest {
    type Output = Option<JoinRequestRow>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(JoinRequestRow, "sql/find_join_request.sql", self.id)
            .fetch_optional(conn)
            .await
    }
}

/// The pending request of `member` to join `group` that can still be
/// decided at `now` (it hasn't expired), locked for update.
#[derive(Debug)]
pub struct LockPendingJoinRequest {
    pub group: GroupId,
    pub member: MemberId,
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for LockPendingJoinRequest {
    type Effect = Write<JoinRequestEntity>;
}

impl Execute<PgSource> for LockPendingJoinRequest {
    type Output = Option<Uuid>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_scalar!(
            "sql/lock_pending_join_request.sql",
            self.group as GroupId,
            self.member as MemberId,
            self.now,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Close the pending request of `member` to join `group` as `state`
/// (approved or rejected) by `decided_by` at `now`, if it can still be
/// decided then; its ID, or `None` if there is none.
#[derive(Debug)]
pub struct DecidePendingJoinRequest {
    pub group: GroupId,
    pub member: MemberId,
    pub state: JoinRequestState,
    pub decided_by: SubjectId,
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for DecidePendingJoinRequest {
    type Effect = Write<JoinRequestEntity>;
}

impl Execute<PgSource> for DecidePendingJoinRequest {
    type Output = Option<Uuid>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_scalar!(
            "sql/decide_pending_join_request.sql",
            self.group as GroupId,
            self.member as MemberId,
            self.state as JoinRequestState,
            self.decided_by as SubjectId,
            self.now,
        )
        .fetch_optional(conn)
        .await
    }
}

/// A page of the pending requests to join `group` that can still be decided
/// at `now`, newest first: those with an ID below `before` (all when
/// `None`).
#[derive(Debug)]
pub struct ListGroupJoinRequestsPage {
    pub group: GroupId,
    /// UTC.
    pub now: PrimitiveDateTime,
    pub before: Option<Uuid>,
    pub limit: i64,
}

impl Query for ListGroupJoinRequestsPage {
    type Effect = (
        Read<JoinRequestEntity>,
        Read<GroupEntity>,
        Read<MemberEntity>,
        Read<SubjectEntity>,
    );
}

impl Execute<PgSource> for ListGroupJoinRequestsPage {
    type Output = Vec<JoinRequestRow>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            JoinRequestRow,
            "sql/list_group_join_requests_page.sql",
            self.group as GroupId,
            self.now,
            self.before,
            self.limit,
        )
        .fetch_all(conn)
        .await
    }
}

/// A page of `member`'s requests in every state, newest first: those with
/// an ID below `before` (all when `None`).
#[derive(Debug)]
pub struct ListMemberJoinRequestsPage {
    pub member: MemberId,
    pub before: Option<Uuid>,
    pub limit: i64,
}

impl Query for ListMemberJoinRequestsPage {
    type Effect = (
        Read<JoinRequestEntity>,
        Read<GroupEntity>,
        Read<MemberEntity>,
        Read<SubjectEntity>,
    );
}

impl Execute<PgSource> for ListMemberJoinRequestsPage {
    type Output = Vec<JoinRequestRow>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            JoinRequestRow,
            "sql/list_member_join_requests_page.sql",
            self.member as MemberId,
            self.before,
            self.limit,
        )
        .fetch_all(conn)
        .await
    }
}

/// A request [`ExpireJoinRequests`] closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpiredJoinRequest {
    pub id: Uuid,
    pub group_id: GroupId,
    pub group_name: String,
    pub member_id: MemberId,
}

/// Mark `expired` every pending request whose `expires_at` is at or before
/// `now`, and return them. Concurrent runs close each request once.
#[derive(Debug)]
pub struct ExpireJoinRequests {
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for ExpireJoinRequests {
    type Effect = (Write<JoinRequestEntity>, Read<GroupEntity>);
}

impl Execute<PgSource> for ExpireJoinRequests {
    type Output = Vec<ExpiredJoinRequest>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(ExpiredJoinRequest, "sql/expire_join_requests.sql", self.now)
            .fetch_all(conn)
            .await
    }
}

/// Delete the requests closed before `closed_before`. Rows deleted.
#[derive(Debug)]
pub struct DeleteClosedJoinRequests {
    /// UTC.
    pub closed_before: PrimitiveDateTime,
}

impl Query for DeleteClosedJoinRequests {
    type Effect = Write<JoinRequestEntity>;
}

impl Execute<PgSource> for DeleteClosedJoinRequests {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"DELETE FROM "membership"."join_request" WHERE "closed_at" < $1"#,
            self.closed_before,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// The active members who may approve a request to join `group` at `now`:
/// root holders, holders of the organization permission `groups_write`,
/// and holders of the group permission `members_write` on `group` or a
/// group above it, each once. A grant counts as the resolver counts it:
/// within its window, held by the member or by a group it counts as a
/// member of (organization roles), or through a direct membership open at
/// `now` (group roles).
#[derive(Debug)]
pub struct JoinRequestApprovers {
    pub group: GroupId,
    /// UTC.
    pub now: PrimitiveDateTime,
    /// `membership.groups.write`.
    pub groups_write: &'static str,
    /// `membership.group.members.write`.
    pub members_write: &'static str,
}

impl Query for JoinRequestApprovers {
    type Effect = (
        Read<GroupEntity>,
        Read<GroupMembershipEntity>,
        Read<OrganizationRoleGrantEntity>,
        Read<GroupRoleGrantEntity>,
        Read<RolePermissionEntity>,
        Read<MemberEntity>,
    );
}

impl Execute<PgSource> for JoinRequestApprovers {
    type Output = Vec<MemberId>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_scalar!(
            "sql/join_request_approvers.sql",
            self.group as GroupId,
            self.now,
            self.groups_write,
            self.members_write,
        )
        .fetch_all(conn)
        .await
    }
}
