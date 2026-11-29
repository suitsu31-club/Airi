//! `ExpireWindows`: deletes memberships and grants whose validity window has
//! closed.
//!
//! The resolver already ignores a row outside its window, so this job only
//! tidies up and announces the change: it deletes the rows, drops the
//! cached permissions of every subject they reached (through the
//! [`MembershipDb`] hook), and publishes [`GroupMemberRemoved`] and
//! [`GrantRemoved`] with [`RemovalReason::Expired`].
//!
//! Notifying a subject some days before a window closes belongs to the
//! notification module (#12), not here.

use crate::entities::db::expiry::{
    DeleteExpiredGroupMemberships, DeleteExpiredGroupRoleGrants,
    DeleteExpiredOrganizationRoleGrants, ExpiredGroupMembership, ExpiredGroupRoleGrant,
    ExpiredOrganizationRoleGrant,
};
use crate::entities::db::grant::{GroupRoleGrantEntity, OrganizationRoleGrantEntity};
use crate::entities::db::group::{GroupEntity, SubjectsInSubtree};
use crate::entities::db::group_membership::GroupMembershipEntity;
use crate::entities::db::subject::{SubjectEntity, SubjectId, subject_of};
use crate::entities::redis::authz::EXPIRY_LOCK;
use crate::events::grant::{GrantHolder, GrantRemoved};
use crate::events::group::GroupMemberRemoved;
use crate::events::{EventSubject, RemovalReason};
use crate::services::authz_cache::{AuthzReport, MembershipDb, committed, rollback};
use crate::utils::time::utc;
use base::Error;
use base::entities::redis::RedisDb;
use kanau::processor::Processor;
use sqlx::Postgres;
use std::time::Duration;
use time::PrimitiveDateTime;
use wakuwaku::entity::ReadWrite;
use wakuwaku::entity::sqlx::transaction::{Either, Transaction, Tx, TxEnd, TxFlow, TxState};
use wakuwaku::entity::tx_effect;
use wakuwaku::iggy::Publisher;
use wakuwaku::{CronJob, CronJobInterval, CronTick};

/// The lock name every replica contends for.
const LOCK_NAME: &str = "expiry";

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
    let holder = match (grant.subject_id, grant.subject_kind, grant.group_id) {
        (Some(id), Some(kind), _) => GrantHolder::Subject(EventSubject::from(subject_of(id, kind))),
        (_, _, Some(group)) => GrantHolder::Group(group.0),
        _ => return None,
    };
    Some(GrantRemoved {
        grant_id: grant.id,
        role_id: grant.role_id.0,
        holder,
        reason: RemovalReason::Expired,
    })
}
