//! The validity-window jobs.
//!
//! [`ExpireWindows`] deletes memberships and grants whose validity window
//! has closed. The resolver already ignores a row outside its window, so
//! this job only tidies up and announces the change: it deletes the rows,
//! drops the cached permissions of every subject they reached (through the
//! [`MembershipDb`] hook), and publishes [`GroupMemberRemoved`] and
//! [`GrantRemoved`] with [`RemovalReason::Expired`].
//!
//! [`AnnounceExpiringWindows`] publishes [`MembershipExpiring`] and
//! [`GrantExpiring`] once for each window that enters the notice period
//! (`expiry_notice_days`, [`MembershipConfig`]); `notification` turns them
//! into notices. Each row records the end it announced, so moving
//! `valid_until` (extending or ending the window) makes it due again.

use crate::config::MembershipConfig;
use crate::entities::db::expiry::{
    DeleteExpiredGroupMemberships, DeleteExpiredGroupRoleGrants,
    DeleteExpiredOrganizationRoleGrants, ExpiredGroupMembership, ExpiredGroupRoleGrant,
    ExpiredOrganizationRoleGrant, ExpiringGroupMembership, ExpiringGroupMemberships,
    ExpiringGroupRoleGrant, ExpiringGroupRoleGrants, ExpiringOrganizationRoleGrant,
    ExpiringOrganizationRoleGrants, MarkGroupMembershipsNoticed, MarkGroupRoleGrantsNoticed,
    MarkOrganizationRoleGrantsNoticed,
};
use crate::entities::db::grant::{GroupRoleGrantEntity, OrganizationRoleGrantEntity};
use crate::entities::db::group::{GroupEntity, GroupId, SubjectsInSubtree};
use crate::entities::db::group_membership::GroupMembershipEntity;
use crate::entities::db::subject::{SubjectEntity, SubjectId, SubjectKind, subject_of};
use crate::entities::redis::authz::EXPIRY_LOCK;
use crate::events::grant::{GrantExpiring, GrantHolder, GrantRemoved};
use crate::events::group::{GroupMemberRemoved, MembershipExpiring};
use crate::events::{EventSubject, RemovalReason};
use crate::services::authz_cache::{AuthzReport, MembershipDb, committed, rollback};
use crate::utils::time::{unix_ms, utc};
use base::Error;
use base::entities::redis::RedisDb;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use sqlx::Postgres;
use std::time::Duration;
use time::PrimitiveDateTime;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::sqlx::transaction::{Either, Transaction, Tx, TxEnd, TxFlow, TxState};
use wakuwaku::entity::{Db, ReadWrite, tx_effect};
use wakuwaku::iggy::Publisher;
use wakuwaku::{CronJob, CronJobInterval, CronTick};

/// The lock name of [`ExpireWindows`].
const LOCK_NAME: &str = "expiry";
/// The lock name of [`AnnounceExpiringWindows`].
const NOTICE_LOCK_NAME: &str = "expiry_notice";
/// Seconds in a day.
const DAY_SECS: u64 = 86_400;

/// Every replica runs it; [`EXPIRY_LOCK`] lets one at a time through, and a
/// replica that finds it taken skips the tick.
pub struct ExpireWindows {
    db: MembershipDb,
    redis: RedisDb<ReadWrite>,
    publisher: Publisher,
}

impl ExpireWindows {
    pub const fn new(db: MembershipDb, redis: RedisDb<ReadWrite>, publisher: Publisher) -> Self {
        Self {
            db,
            redis,
            publisher,
        }
    }

    /// Delete what expired at `now`, then announce it.
    async fn expire(&self, now: PrimitiveDateTime) -> Result<(), Error> {
        let expired = committed(self.db.process(Transaction(ExpireFlow::Start(now))).await)?;
        if expired.is_empty() {
            return Ok(());
        }
        tracing::info!(
            memberships = expired.memberships.len(),
            group_grants = expired.group_grants.len(),
            organization_grants = expired.organization_grants.len(),
            "deleted expired memberships and grants"
        );
        self.publisher
            .publish_batch(expired.memberships.iter().map(membership_removed))
            .await?;
        self.publisher
            .publish_batch(
                expired.group_grants.iter().map(group_grant_removed).chain(
                    expired
                        .organization_grants
                        .iter()
                        .filter_map(organization_grant_removed),
                ),
            )
            .await?;
        Ok(())
    }
}

impl Processor<CronTick> for ExpireWindows {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, tick: CronTick) -> Result<(), Error> {
        let Some(now) = utc(tick.fired_at) else {
            return Ok(());
        };
        let Some(token) = self.redis.process(EXPIRY_LOCK.try_lock(LOCK_NAME)).await? else {
            return Ok(());
        };
        let expired = self.expire(now).await;
        // Release even after a failure, so the next tick need not wait for
        // the TTL; the lock is only an optimization over idempotent deletes.
        let released = self.redis.process(token.release()).await;
        expired?;
        released?;
        Ok(())
    }
}

impl CronJob for ExpireWindows {
    const INTERVAL: CronJobInterval = CronJobInterval::AtLeast(Duration::from_secs(60));
}

/// What one run deleted.
#[derive(Debug, Default)]
struct Expired {
    group_grants: Vec<ExpiredGroupRoleGrant>,
    memberships: Vec<ExpiredGroupMembership>,
    organization_grants: Vec<ExpiredOrganizationRoleGrant>,
}

impl Expired {
    fn is_empty(&self) -> bool {
        self.group_grants.is_empty()
            && self.memberships.is_empty()
            && self.organization_grants.is_empty()
    }
}

enum ExpireFlow {
    Start(PrimitiveDateTime),
    End(TxEnd<ExpireFlow>),
}

tx_effect! {
    enum ExpireEffect {
        write GroupRoleGrantEntity,
        write GroupMembershipEntity,
        write OrganizationRoleGrantEntity,
        read SubjectEntity,
        read GroupEntity,
    }
}

impl From<TxEnd<ExpireFlow>> for ExpireFlow {
    fn from(end: TxEnd<ExpireFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for ExpireFlow {
    type Capability = ExpireEffect;
    type Database = Postgres;
    type Commit = Expired;
    type Abort = Error;
    type Report = AuthzReport;

    async fn step(tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let now = match state {
            Self::Start(now) => now,
            end @ Self::End(_) => return tx.end(end).await,
        };
        // The grants of expired memberships go first, so each is announced
        // instead of vanishing with the membership's cascade.
        let (tx, group_grants) = tx.run(DeleteExpiredGroupRoleGrants { now }).await;
        let group_grants = match group_grants {
            Ok(rows) => rows,
            Err(error) => return tx.end(Self::End(rollback(error.into()))).await,
        };
        let (tx, memberships) = tx.run(DeleteExpiredGroupMemberships { now }).await;
        let memberships = match memberships {
            Ok(rows) => rows,
            Err(error) => return tx.end(Self::End(rollback(error.into()))).await,
        };
        let (mut tx, organization_grants) =
            tx.run(DeleteExpiredOrganizationRoleGrants { now }).await;
        let organization_grants = match organization_grants {
            Ok(rows) => rows,
            Err(error) => return tx.end(Self::End(rollback(error.into()))).await,
        };

        let mut subjects: Vec<SubjectId> = group_grants
            .iter()
            .map(|grant| grant.subject_id)
            .chain(memberships.iter().map(|membership| membership.subject_id))
            .chain(
                organization_grants
                    .iter()
                    .filter_map(|grant| grant.subject_id),
            )
            .collect();
        // A grant on a group reached every member of its subtree.
        for group in organization_grants
            .iter()
            .filter_map(|grant| grant.group_id)
        {
            let (next, reached) = tx.run(SubjectsInSubtree { group }).await;
            tx = next;
            match reached {
                Ok(reached) => subjects.extend(reached),
                Err(error) => return tx.end(Self::End(rollback(error.into()))).await,
            }
        }
        subjects.sort_unstable_by_key(|subject| subject.0);
        subjects.dedup();

        let end = TxEnd::Commit {
            output: Expired {
                group_grants,
                memberships,
                organization_grants,
            },
            report: AuthzReport {
                subjects,
                groups: Vec::new(),
                resources: Vec::new(),
            },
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

fn membership_removed(membership: &ExpiredGroupMembership) -> GroupMemberRemoved {
    GroupMemberRemoved {
        group_id: membership.group_id.0,
        subject: subject_of(membership.subject_id, membership.subject_kind).into(),
        reason: RemovalReason::Expired,
    }
}

fn group_grant_removed(grant: &ExpiredGroupRoleGrant) -> GrantRemoved {
    GrantRemoved {
        grant_id: grant.id,
        role_id: grant.role_id.0,
        holder: GrantHolder::GroupSubject {
            group: grant.group_id.0,
            subject: subject_of(grant.subject_id, grant.subject_kind).into(),
        },
        reason: RemovalReason::Expired,
    }
}

/// `None` for a row without a holder, which the table's checks rule out.
fn organization_grant_removed(grant: &ExpiredOrganizationRoleGrant) -> Option<GrantRemoved> {
    Some(GrantRemoved {
        grant_id: grant.id,
        role_id: grant.role_id.0,
        holder: organization_holder(grant.subject_id, grant.subject_kind, grant.group_id)?,
        reason: RemovalReason::Expired,
    })
}

/// The holder of an organization grant; `None` without one, which the
/// table's checks rule out.
fn organization_holder(
    subject_id: Option<SubjectId>,
    subject_kind: Option<SubjectKind>,
    group_id: Option<GroupId>,
) -> Option<GrantHolder> {
    match (subject_id, subject_kind, group_id) {
        (Some(id), Some(kind), _) => Some(GrantHolder::Subject(EventSubject::from(subject_of(
            id, kind,
        )))),
        (_, _, Some(group)) => Some(GrantHolder::Group(group.0)),
        _ => None,
    }
}

/// Every replica runs it; [`EXPIRY_LOCK`] lets one at a time through, and a
/// replica that finds it taken skips the tick.
///
/// It announces first and records the announced ends after, so a failure
/// in between announces those windows again on the next tick instead of
/// never; `notification` delivers each end of a window once.
pub struct AnnounceExpiringWindows {
    db: Db<PgSource, ReadWrite>,
    redis: RedisDb<ReadWrite>,
    config: ConfigLoader,
    publisher: Publisher,
}

impl AnnounceExpiringWindows {
    pub const fn new(
        db: Db<PgSource, ReadWrite>,
        redis: RedisDb<ReadWrite>,
        config: ConfigLoader,
        publisher: Publisher,
    ) -> Self {
        Self {
            db,
            redis,
            config,
            publisher,
        }
    }

    /// Announce the windows open at `now` that close after it and at or
    /// before `ends_by`, then record their ends.
    async fn announce(
        &self,
        now: PrimitiveDateTime,
        ends_by: PrimitiveDateTime,
    ) -> Result<(), Error> {
        let memberships = self
            .db
            .process(ExpiringGroupMemberships { now, ends_by })
            .await?;
        let group_grants = self
            .db
            .process(ExpiringGroupRoleGrants { now, ends_by })
            .await?;
        let organization_grants = self
            .db
            .process(ExpiringOrganizationRoleGrants { now, ends_by })
            .await?;
        if memberships.is_empty() && group_grants.is_empty() && organization_grants.is_empty() {
            return Ok(());
        }
        tracing::info!(
            memberships = memberships.len(),
            group_grants = group_grants.len(),
            organization_grants = organization_grants.len(),
            "announcing expiring memberships and grants"
        );
        self.publisher
            .publish_batch(memberships.iter().map(membership_expiring))
            .await?;
        self.publisher
            .publish_batch(
                group_grants.iter().map(group_grant_expiring).chain(
                    organization_grants
                        .iter()
                        .filter_map(organization_grant_expiring),
                ),
            )
            .await?;
        self.db
            .process(MarkGroupMembershipsNoticed { memberships })
            .await?;
        self.db
            .process(MarkGroupRoleGrantsNoticed {
                grants: group_grants,
            })
            .await?;
        self.db
            .process(MarkOrganizationRoleGrantsNoticed {
                grants: organization_grants,
            })
            .await?;
        Ok(())
    }
}

impl Processor<CronTick> for AnnounceExpiringWindows {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, tick: CronTick) -> Result<(), Error> {
        let config = self
            .config
            .process(LoadConfig::<MembershipConfig>::new())
            .await?;
        if config.expiry_notice_days == 0 {
            return Ok(());
        }
        let notice = Duration::from_secs(u64::from(config.expiry_notice_days) * DAY_SECS);
        let (Some(now), Some(ends_by)) = (
            utc(tick.fired_at),
            tick.fired_at.checked_add(notice).and_then(utc),
        ) else {
            return Ok(());
        };
        let Some(token) = self
            .redis
            .process(EXPIRY_LOCK.try_lock(NOTICE_LOCK_NAME))
            .await?
        else {
            return Ok(());
        };
        let announced = self.announce(now, ends_by).await;
        // Release even after a failure, so the next tick need not wait for
        // the TTL.
        let released = self.redis.process(token.release()).await;
        announced?;
        released?;
        Ok(())
    }
}

impl CronJob for AnnounceExpiringWindows {
    const INTERVAL: CronJobInterval = CronJobInterval::AtLeast(Duration::from_secs(300));
}

fn membership_expiring(membership: &ExpiringGroupMembership) -> MembershipExpiring {
    MembershipExpiring {
        group_id: membership.group_id.0,
        group_name: membership.group_name.clone(),
        subject: subject_of(membership.subject_id, membership.subject_kind).into(),
        valid_until_ms: unix_ms(membership.valid_until),
    }
}

fn group_grant_expiring(grant: &ExpiringGroupRoleGrant) -> GrantExpiring {
    GrantExpiring {
        grant_id: grant.id,
        role_id: grant.role_id.0,
        role_name: grant.role_name.clone(),
        holder: GrantHolder::GroupSubject {
            group: grant.group_id.0,
            subject: subject_of(grant.subject_id, grant.subject_kind).into(),
        },
        group_name: Some(grant.group_name.clone()),
        valid_until_ms: unix_ms(grant.valid_until),
    }
}

/// `None` for a row without a holder, which the table's checks rule out.
fn organization_grant_expiring(grant: &ExpiringOrganizationRoleGrant) -> Option<GrantExpiring> {
    Some(GrantExpiring {
        grant_id: grant.id,
        role_id: grant.role_id.0,
        role_name: grant.role_name.clone(),
        holder: organization_holder(grant.subject_id, grant.subject_kind, grant.group_id)?,
        group_name: grant.group_name.clone(),
        valid_until_ms: unix_ms(grant.valid_until),
    })
}
