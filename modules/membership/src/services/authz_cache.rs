//! Keeping the permission and access caches honest.
//!
//! [`SUBJECT_AUTHZ`] and [`GROUP_ANCESTORS`] cache what the resolver reads;
//! [`SUBJECT_ACCESS`] and [`ACCESS_RULES`] what access checks read. The
//! rule that keeps them right: **every write that can change a check or
//! access result is a transaction flow with `type Report = AuthzReport`,
//! run through [`MembershipDb`]**. After the transaction ends, its hook
//! ([`InvalidateAuthz`]) drops the cache entries of every subject, group
//! and resource the report names, so the next check reloads from the
//! primary.
//!
//! [`MembershipDb`] runs single queries too, but without the hook: only
//! writes that can't affect a check (profile fields, contact addresses, a
//! group's name, slug or description, a role's name or description) may run
//! outside a flow.
//!
//! Every flow has the same shape: `enum XFlow { Start(..), End(TxEnd<XFlow>) }`
//! with `Abort = base::Error` and `Report = AuthzReport`, a capability
//! declared with `tx_effect!`, and one `step` that runs its queries in
//! sequence and ends. On the first error it ends with
//! `TxEnd::Rollback { output: error.into(), report: AuthzReport::default() }`;
//! `Commit` carries the operation's output. The service runs it with
//! `committed(self.db.process(Transaction(XFlow::Start(..))).await)`.
//!
//! ```ignore
//! use sqlx::Postgres;
//! use wakuwaku::entity::sqlx::transaction::{Either, Transaction, Tx, TxEnd, TxFlow, TxState};
//! use wakuwaku::entity::tx_effect;
//!
//! enum MoveFlow {
//!     Start(GroupId),
//!     End(TxEnd<MoveFlow>),
//! }
//!
//! tx_effect! {
//!     enum MoveEffect { write GroupEntity, read GroupMembershipEntity }
//! }
//!
//! impl From<TxEnd<MoveFlow>> for MoveFlow {
//!     fn from(end: TxEnd<MoveFlow>) -> Self {
//!         Self::End(end)
//!     }
//! }
//!
//! impl TxFlow for MoveFlow {
//!     type Capability = MoveEffect;
//!     type Database = Postgres;
//!     type Commit = Vec<SubjectId>;
//!     type Abort = Error;
//!     type Report = AuthzReport;
//!
//!     async fn step(tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
//!         let group = match state {
//!             Self::Start(group) => group,
//!             end @ Self::End(_) => return tx.end(end).await,
//!         };
//!         let (tx, locked) = tx.run(AdvisoryXactLock(GROUP_TREE_LOCK)).await;
//!         if let Err(error) = locked {
//!             return tx.end(Self::End(rollback(error.into()))).await;
//!         }
//!         let (tx, subjects) = tx.run(SubjectsInSubtree { group }).await;
//!         let end = match subjects {
//!             Ok(subjects) => TxEnd::Commit {
//!                 report: AuthzReport {
//!                     subjects: subjects.clone(),
//!                     groups: vec![group],
//!                     resources: Vec::new(),
//!                 },
//!                 output: subjects,
//!             },
//!             Err(error) => rollback(error.into()),
//!         };
//!         tx.end(Self::End(end)).await
//!     }
//!
//!     fn finished(self) -> Either<Self, TxEnd<Self>> {
//!         match self {
//!             Self::End(end) => Either::Right(end),
//!             state => Either::Left(state),
//!         }
//!     }
//! }
//!
//! let subjects = committed(db.process(Transaction(MoveFlow::Start(group))).await)?;
//! ```
//!
//! The unit tests hold this flow, so it keeps compiling.

use crate::entities::db::access_rule::ResourceKey;
use crate::entities::db::group::GroupId;
use crate::entities::db::subject::SubjectId;
use crate::entities::redis::access::{ACCESS_RULES, SUBJECT_ACCESS};
use crate::entities::redis::authz::{GROUP_ANCESTORS, SUBJECT_AUTHZ};
use base::Error;
use base::entities::redis::RedisDb;
use kanau::processor::Processor;
use std::convert::Infallible;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::sqlx::transaction::hook::AfterTransaction;
use wakuwaku::entity::sqlx::transaction::{TxEnd, TxError, TxFinalState, TxFlow, TxOutput};
use wakuwaku::entity::{Db, ReadWrite};

/// What a flow changed that the caches hold: the subjects whose effective
/// permissions or access may differ, the groups whose ancestors may differ,
/// and the resources whose access rule may differ.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuthzReport {
    pub subjects: Vec<SubjectId>,
    pub groups: Vec<GroupId>,
    pub resources: Vec<ResourceKey>,
}

impl AuthzReport {
    /// A report naming one subject.
    pub fn subject(subject: SubjectId) -> Self {
        Self {
            subjects: vec![subject],
            ..Self::default()
        }
    }

    /// A report naming one resource.
    pub fn resource(resource: ResourceKey) -> Self {
        Self {
            resources: vec![resource],
            ..Self::default()
        }
    }
}

/// The transaction hook: after a commit (or a commit whose outcome was
/// lost), drops the cache entries the report names. Does nothing after a
/// rollback.
#[derive(Clone)]
pub struct InvalidateAuthz {
    redis: RedisDb<ReadWrite>,
}

impl InvalidateAuthz {
    pub const fn new(redis: RedisDb<ReadWrite>) -> Self {
        Self { redis }
    }
}

impl Processor<TxFinalState<AuthzReport>> for InvalidateAuthz {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, state: TxFinalState<AuthzReport>) -> Result<(), Error> {
        let report = match state {
            TxFinalState::Committed(report) | TxFinalState::CommitUnknown(report) => report,
            TxFinalState::RolledBack(_) => return Ok(()),
        };
        for subject in &report.subjects {
            self.redis.process(SUBJECT_AUTHZ.remove(subject)).await?;
            self.redis.process(SUBJECT_ACCESS.remove(subject)).await?;
        }
        for group in &report.groups {
            self.redis.process(GROUP_ANCESTORS.remove(group)).await?;
        }
        for resource in &report.resources {
            self.redis.process(ACCESS_RULES.remove(resource)).await?;
        }
        Ok(())
    }
}

/// Logs a failed invalidation. The entries it couldn't drop expire with
/// their TTL.
#[derive(Debug, Clone, Copy)]
pub struct LogHookError;

impl Processor<Error> for LogHookError {
    type Output = ();
    type Error = Infallible;

    async fn process(&self, error: Error) -> Result<(), Infallible> {
        tracing::error!(%error, "failed to drop cached permissions after a transaction");
        Ok(())
    }
}

/// The handle every write of this module goes through: transaction flows run
/// [`InvalidateAuthz`] after they end; single queries pass through.
pub type MembershipDb = AfterTransaction<Db<PgSource, ReadWrite>, InvalidateAuthz, LogHookError>;

/// Wrap the primary `pg` with the cache invalidation hook on `redis`.
pub const fn membership_db(pg: Db<PgSource, ReadWrite>, redis: RedisDb<ReadWrite>) -> MembershipDb {
    AfterTransaction::new(pg, InvalidateAuthz::new(redis), LogHookError)
}

/// The commit output of a flow whose `Abort` is [`Error`], or why it didn't
/// commit.
pub fn committed<C>(result: Result<TxOutput<C, Error>, TxError>) -> Result<C, Error> {
    match result? {
        TxOutput::Committed(output) => Ok(output),
        TxOutput::RolledBack(error) => Err(error),
    }
}

/// The end of a flow that failed with `error`: roll back, and invalidate
/// nothing.
pub fn rollback<F>(error: Error) -> TxEnd<F>
where
    F: TxFlow<Abort = Error, Report = AuthzReport>,
{
    TxEnd::Rollback {
        output: error,
        report: AuthzReport::default(),
    }
}

#[cfg(test)]
mod tests {
    //! The flow of the module docs, so the pattern keeps compiling.

    use super::*;
    use crate::entities::db::group::{GroupEntity, SubjectsInSubtree};
    use crate::entities::db::group_membership::GroupMembershipEntity;
    use crate::entities::db::lock::{AdvisoryXactLock, GROUP_TREE_LOCK};
    use sqlx::Postgres;
    use wakuwaku::entity::sqlx::transaction::{Either, Transaction, Tx, TxState};
    use wakuwaku::entity::tx_effect;

    enum MoveFlow {
        Start(GroupId),
        End(TxEnd<MoveFlow>),
    }

    tx_effect! {
        enum MoveEffect { write GroupEntity, read GroupMembershipEntity }
    }

    impl From<TxEnd<MoveFlow>> for MoveFlow {
        fn from(end: TxEnd<MoveFlow>) -> Self {
            Self::End(end)
        }
    }

    impl TxFlow for MoveFlow {
        type Capability = MoveEffect;
        type Database = Postgres;
        type Commit = Vec<SubjectId>;
        type Abort = Error;
        type Report = AuthzReport;

        async fn step(tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
            let group = match state {
                Self::Start(group) => group,
                end @ Self::End(_) => return tx.end(end).await,
            };
            let (tx, locked) = tx.run(AdvisoryXactLock(GROUP_TREE_LOCK)).await;
            if let Err(error) = locked {
                return tx.end(Self::End(rollback(error.into()))).await;
            }
            let (tx, subjects) = tx.run(SubjectsInSubtree { group }).await;
            let end = match subjects {
                Ok(subjects) => TxEnd::Commit {
                    report: AuthzReport {
                        subjects: subjects.clone(),
                        groups: vec![group],
                        resources: Vec::new(),
                    },
                    output: subjects,
                },
                Err(error) => rollback(error.into()),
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

    #[allow(dead_code)]
    async fn run_move(db: &MembershipDb, group: GroupId) -> Result<Vec<SubjectId>, Error> {
        committed(db.process(Transaction(MoveFlow::Start(group))).await)
    }
}
