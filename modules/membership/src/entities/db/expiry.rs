//! Queries of the cron jobs: the memberships and grants whose validity
//! window has closed ([`ExpireWindows`](crate::hooks::expiry::ExpireWindows))
//! or is about to
//! ([`AnnounceExpiringWindows`](crate::hooks::expiry::AnnounceExpiringWindows)),
//! the members and service accounts whose restore delay has passed
//! ([`PurgeDeletedSubjects`](crate::hooks::purge::PurgeDeletedSubjects)),
//! and the invited members who never finished enrolment
//! ([`PurgeUnenrolledMembers`](crate::hooks::purge::PurgeUnenrolledMembers)).

use crate::entities::db::contact_address::ContactAddressEntity;
use crate::entities::db::grant::{GroupRoleGrantEntity, OrganizationRoleGrantEntity};
use crate::entities::db::group::{GroupEntity, GroupId};
use crate::entities::db::group_membership::GroupMembershipEntity;
use crate::entities::db::invitation::InvitationEntity;
use crate::entities::db::invitation_tree::InvitationTreeEntity;
use crate::entities::db::join_request::JoinRequestEntity;
use crate::entities::db::member::MemberEntity;
use crate::entities::db::role::{RoleEntity, RoleId};
use crate::entities::db::service_account::ServiceAccountEntity;
use crate::entities::db::subject::{SubjectEntity, SubjectId, SubjectKind};
use sqlx::PgConnection;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Execute, Query, Read, Write};

/// A group-role grant the expiry job deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpiredGroupRoleGrant {
    pub id: Uuid,
    pub role_id: RoleId,
    pub group_id: GroupId,
    pub subject_id: SubjectId,
    pub subject_kind: SubjectKind,
}

/// Delete every group-role grant whose own window or whose membership's
/// window closed at or before `now`, and return them. Deleting the grants
/// of an expired membership here, before the membership itself, lets the
/// job announce each of them instead of losing them to the cascade.
#[derive(Debug)]
pub struct DeleteExpiredGroupRoleGrants {
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for DeleteExpiredGroupRoleGrants {
    type Effect = (
        Write<GroupRoleGrantEntity>,
        Read<GroupMembershipEntity>,
        Read<SubjectEntity>,
    );
}

impl Execute<PgSource> for DeleteExpiredGroupRoleGrants {
    type Output = Vec<ExpiredGroupRoleGrant>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            ExpiredGroupRoleGrant,
            "sql/delete_expired_group_role_grants.sql",
            self.now,
        )
        .fetch_all(conn)
        .await
    }
}

/// A direct membership the expiry job deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExpiredGroupMembership {
    pub group_id: GroupId,
    pub subject_id: SubjectId,
    pub subject_kind: SubjectKind,
}

/// Delete every membership whose window closed at or before `now`, and
/// return them. Their group-role grants cascade; run
/// [`DeleteExpiredGroupRoleGrants`] first to collect them.
#[derive(Debug)]
pub struct DeleteExpiredGroupMemberships {
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for DeleteExpiredGroupMemberships {
    type Effect = (
        Write<GroupMembershipEntity>,
        Write<GroupRoleGrantEntity>,
        Read<SubjectEntity>,
    );
}

impl Execute<PgSource> for DeleteExpiredGroupMemberships {
    type Output = Vec<ExpiredGroupMembership>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            ExpiredGroupMembership,
            "sql/delete_expired_group_memberships.sql",
            self.now,
        )
        .fetch_all(conn)
        .await
    }
}

/// An organization-role grant the expiry job deleted. Exactly one holder is
/// set: `subject_id` with `subject_kind`, or `group_id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpiredOrganizationRoleGrant {
    pub id: Uuid,
    pub role_id: RoleId,
    pub subject_id: Option<SubjectId>,
    pub subject_kind: Option<SubjectKind>,
    pub group_id: Option<GroupId>,
}

/// Delete every organization-role grant whose window closed at or before
/// `now`, and return them.
#[derive(Debug)]
pub struct DeleteExpiredOrganizationRoleGrants {
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for DeleteExpiredOrganizationRoleGrants {
    type Effect = Write<OrganizationRoleGrantEntity>;
}

impl Execute<PgSource> for DeleteExpiredOrganizationRoleGrants {
    type Output = Vec<ExpiredOrganizationRoleGrant>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            ExpiredOrganizationRoleGrant,
            r#"DELETE FROM "membership"."organization_role_grant"
               WHERE "valid_until" <= $1
               RETURNING "id", "role_id" AS "role_id: RoleId",
                   "subject_id" AS "subject_id?: SubjectId",
                   "subject_kind" AS "subject_kind?: SubjectKind",
                   "group_id" AS "group_id?: GroupId""#,
            self.now,
        )
        .fetch_all(conn)
        .await
    }
}

/// A membership whose window enters the notice period.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpiringGroupMembership {
    pub group_id: GroupId,
    pub group_name: String,
    pub subject_id: SubjectId,
    pub subject_kind: SubjectKind,
    /// UTC.
    pub valid_until: PrimitiveDateTime,
}

/// Every membership open at `now` whose window closes after `now` and at or
/// before `ends_by`, and isn't announced at that end yet.
#[derive(Debug)]
pub struct ExpiringGroupMemberships {
    /// UTC.
    pub now: PrimitiveDateTime,
    /// UTC.
    pub ends_by: PrimitiveDateTime,
}

impl Query for ExpiringGroupMemberships {
    type Effect = (
        Read<GroupMembershipEntity>,
        Read<GroupEntity>,
        Read<SubjectEntity>,
    );
}

impl Execute<PgSource> for ExpiringGroupMemberships {
    type Output = Vec<ExpiringGroupMembership>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            ExpiringGroupMembership,
            "sql/expiring_group_memberships.sql",
            self.now,
            self.ends_by,
        )
        .fetch_all(conn)
        .await
    }
}

/// Record that each of `memberships` was announced at its end. A membership
/// whose window moved since is left due.
#[derive(Debug)]
pub struct MarkGroupMembershipsNoticed {
    pub memberships: Vec<ExpiringGroupMembership>,
}

impl Query for MarkGroupMembershipsNoticed {
    type Effect = Write<GroupMembershipEntity>;
}

impl Execute<PgSource> for MarkGroupMembershipsNoticed {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let groups: Vec<Uuid> = self.memberships.iter().map(|row| row.group_id.0).collect();
        let subjects: Vec<Uuid> = self
            .memberships
            .iter()
            .map(|row| row.subject_id.0)
            .collect();
        let ends: Vec<PrimitiveDateTime> =
            self.memberships.iter().map(|row| row.valid_until).collect();
        let done = sqlx::query_file!(
            "sql/mark_group_memberships_noticed.sql",
            &groups[..],
            &subjects[..],
            &ends[..],
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// An organization-role grant whose window enters the notice period.
/// Exactly one holder is set: `subject_id` with `subject_kind`, or
/// `group_id` with `group_name`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpiringOrganizationRoleGrant {
    pub id: Uuid,
    pub role_id: RoleId,
    pub role_name: String,
    pub subject_id: Option<SubjectId>,
    pub subject_kind: Option<SubjectKind>,
    pub group_id: Option<GroupId>,
    pub group_name: Option<String>,
    /// UTC.
    pub valid_until: PrimitiveDateTime,
}

/// Every organization-role grant open at `now` whose window closes after
/// `now` and at or before `ends_by`, and isn't announced at that end yet.
#[derive(Debug)]
pub struct ExpiringOrganizationRoleGrants {
    /// UTC.
    pub now: PrimitiveDateTime,
    /// UTC.
    pub ends_by: PrimitiveDateTime,
}

impl Query for ExpiringOrganizationRoleGrants {
    type Effect = (
        Read<OrganizationRoleGrantEntity>,
        Read<RoleEntity>,
        Read<GroupEntity>,
    );
}

impl Execute<PgSource> for ExpiringOrganizationRoleGrants {
    type Output = Vec<ExpiringOrganizationRoleGrant>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            ExpiringOrganizationRoleGrant,
            "sql/expiring_organization_role_grants.sql",
            self.now,
            self.ends_by,
        )
        .fetch_all(conn)
        .await
    }
}

/// Record that each of `grants` was announced at its end. A grant whose
/// window moved since is left due.
#[derive(Debug)]
pub struct MarkOrganizationRoleGrantsNoticed {
    pub grants: Vec<ExpiringOrganizationRoleGrant>,
}

impl Query for MarkOrganizationRoleGrantsNoticed {
    type Effect = Write<OrganizationRoleGrantEntity>;
}

impl Execute<PgSource> for MarkOrganizationRoleGrantsNoticed {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let ids: Vec<Uuid> = self.grants.iter().map(|row| row.id).collect();
        let ends: Vec<PrimitiveDateTime> = self.grants.iter().map(|row| row.valid_until).collect();
        let done = sqlx::query_file!(
            "sql/mark_organization_role_grants_noticed.sql",
            &ids[..],
            &ends[..],
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// A group-role grant whose own window enters the notice period.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpiringGroupRoleGrant {
    pub id: Uuid,
    pub role_id: RoleId,
    pub role_name: String,
    pub group_id: GroupId,
    pub group_name: String,
    pub subject_id: SubjectId,
    pub subject_kind: SubjectKind,
    /// UTC.
    pub valid_until: PrimitiveDateTime,
}

/// Every group-role grant open at `now` whose own window closes after `now`
/// and at or before `ends_by`, before its membership's, and isn't announced
/// at that end yet. A grant whose membership closes at or before it ends
/// with the membership, announced by [`ExpiringGroupMemberships`].
#[derive(Debug)]
pub struct ExpiringGroupRoleGrants {
    /// UTC.
    pub now: PrimitiveDateTime,
    /// UTC.
    pub ends_by: PrimitiveDateTime,
}

impl Query for ExpiringGroupRoleGrants {
    type Effect = (
        Read<GroupRoleGrantEntity>,
        Read<GroupMembershipEntity>,
        Read<RoleEntity>,
        Read<GroupEntity>,
        Read<SubjectEntity>,
    );
}

impl Execute<PgSource> for ExpiringGroupRoleGrants {
    type Output = Vec<ExpiringGroupRoleGrant>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            ExpiringGroupRoleGrant,
            "sql/expiring_group_role_grants.sql",
            self.now,
            self.ends_by,
        )
        .fetch_all(conn)
        .await
    }
}

/// Record that each of `grants` was announced at its end. A grant whose
/// window moved since is left due.
#[derive(Debug)]
pub struct MarkGroupRoleGrantsNoticed {
    pub grants: Vec<ExpiringGroupRoleGrant>,
}

impl Query for MarkGroupRoleGrantsNoticed {
    type Effect = Write<GroupRoleGrantEntity>;
}

impl Execute<PgSource> for MarkGroupRoleGrantsNoticed {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let ids: Vec<Uuid> = self.grants.iter().map(|row| row.id).collect();
        let ends: Vec<PrimitiveDateTime> = self.grants.iter().map(|row| row.valid_until).collect();
        let done = sqlx::query_file!(
            "sql/mark_group_role_grants_noticed.sql",
            &ids[..],
            &ends[..],
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// Delete every member deleted at or before `deleted_before`, through its
/// `membership.subject` row: its contact addresses, memberships, grants,
/// invitation and join requests cascade, and the invitations it created,
/// the join requests it decided and the invitation tree forget it. Returns
/// their IDs.
#[derive(Debug)]
pub struct PurgeDeletedMembers {
    /// UTC.
    pub deleted_before: PrimitiveDateTime,
}

impl Query for PurgeDeletedMembers {
    type Effect = (
        Write<SubjectEntity>,
        Write<MemberEntity>,
        Write<ContactAddressEntity>,
        Write<GroupMembershipEntity>,
        Write<OrganizationRoleGrantEntity>,
        Write<GroupRoleGrantEntity>,
        Write<InvitationEntity>,
        Write<InvitationTreeEntity>,
        Write<JoinRequestEntity>,
    );
}

impl Execute<PgSource> for PurgeDeletedMembers {
    type Output = Vec<SubjectId>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let rows = sqlx::query_file!("sql/purge_deleted_members.sql", self.deleted_before)
            .fetch_all(conn)
            .await?;
        Ok(rows.into_iter().map(|row| row.id).collect())
    }
}

/// Delete every service account deleted at or before `deleted_before`,
/// through its `membership.subject` row: its memberships and grants
/// cascade, and the invitations it created, the join requests it decided
/// and the invitation tree forget it. Returns their IDs.
#[derive(Debug)]
pub struct PurgeDeletedServiceAccounts {
    /// UTC.
    pub deleted_before: PrimitiveDateTime,
}

impl Query for PurgeDeletedServiceAccounts {
    type Effect = (
        Write<SubjectEntity>,
        Write<ServiceAccountEntity>,
        Write<GroupMembershipEntity>,
        Write<OrganizationRoleGrantEntity>,
        Write<GroupRoleGrantEntity>,
        Write<InvitationEntity>,
        Write<InvitationTreeEntity>,
        Write<JoinRequestEntity>,
    );
}

impl Execute<PgSource> for PurgeDeletedServiceAccounts {
    type Output = Vec<SubjectId>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let rows = sqlx::query_file!(
            "sql/purge_deleted_service_accounts.sql",
            self.deleted_before
        )
        .fetch_all(conn)
        .await?;
        Ok(rows.into_iter().map(|row| row.id).collect())
    }
}

/// Delete every `invited` member created at or before `created_before`
/// that isn't the member of an individual invitation still unexpired at
/// `now`, with its row of the invitation tree (it never became active),
/// through its `membership.subject` row. Returns their IDs. Members locked
/// by a concurrent activation are left for the next run.
#[derive(Debug)]
pub struct DeleteUnenrolledMembers {
    /// UTC.
    pub created_before: PrimitiveDateTime,
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for DeleteUnenrolledMembers {
    type Effect = (
        Write<SubjectEntity>,
        Write<MemberEntity>,
        Write<ContactAddressEntity>,
        Write<GroupMembershipEntity>,
        Write<OrganizationRoleGrantEntity>,
        Write<GroupRoleGrantEntity>,
        Write<InvitationEntity>,
        Write<InvitationTreeEntity>,
    );
}

impl Execute<PgSource> for DeleteUnenrolledMembers {
    type Output = Vec<SubjectId>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let rows = sqlx::query_file!(
            "sql/delete_unenrolled_members.sql",
            self.created_before,
            self.now,
        )
        .fetch_all(conn)
        .await?;
        Ok(rows.into_iter().map(|row| row.id).collect())
    }
}
