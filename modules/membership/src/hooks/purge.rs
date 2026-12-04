//! The purge jobs.
//!
//! [`PurgeDeletedSubjects`] deletes members and service accounts whose
//! restore delay has passed. A deleted member or service account is a
//! tombstone that root or an identity admin can restore for
//! `purge_after_days` ([`MembershipConfig`]). After that, this job deletes
//! its `membership.subject` row; its contact addresses, memberships and
//! grants cascade, and so do the personal data other modules keep for it.
//! It publishes [`MemberPurged`] and [`ServiceAccountPurged`].
//!
//! [`PurgeUnenrolledMembers`] deletes the members invitations created that
//! never finished enrolment: still `invited` after `enrolment_hours`
//! ([`InvitationConfig`]), unless they are the member of an individual
//! invitation that hasn't expired. Their row of the invitation tree goes
//! with them. It publishes [`MemberPurged`].

use crate::config::{InvitationConfig, MembershipConfig};
use crate::entities::db::contact_address::ContactAddressEntity;
use crate::entities::db::expiry::{
    DeleteUnenrolledMembers, PurgeDeletedMembers, PurgeDeletedServiceAccounts,
};
use crate::entities::db::grant::{GroupRoleGrantEntity, OrganizationRoleGrantEntity};
use crate::entities::db::group_membership::GroupMembershipEntity;
use crate::entities::db::invitation::InvitationEntity;
use crate::entities::db::invitation_tree::InvitationTreeEntity;
use crate::entities::db::join_request::JoinRequestEntity;
use crate::entities::db::member::MemberEntity;
use crate::entities::db::service_account::ServiceAccountEntity;
use crate::entities::db::subject::{SubjectEntity, SubjectId};
use crate::events::member::MemberPurged;
use crate::events::service_account::ServiceAccountPurged;
use crate::services::authz_cache::{AuthzReport, MembershipDb, committed, rollback};
use crate::utils::time::utc;
use base::Error;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use sqlx::Postgres;
use std::time::Duration;
use time::PrimitiveDateTime;
use wakuwaku::entity::sqlx::transaction::{Either, Transaction, Tx, TxEnd, TxFlow, TxState};
use wakuwaku::entity::tx_effect;
use wakuwaku::iggy::Publisher;
use wakuwaku::{CronJob, CronJobInterval, CronTick};

/// Seconds in a day.
const DAY_SECS: u64 = 86_400;
/// Seconds in an hour.
const HOUR_SECS: u64 = 3_600;

/// Every replica runs it without a lock: concurrent runs hand each row to
/// exactly one `DELETE`, so each subject is purged and announced once.
pub struct PurgeDeletedSubjects {
    db: MembershipDb,
    config: ConfigLoader,
    publisher: Publisher,
}

impl PurgeDeletedSubjects {
    pub const fn new(db: MembershipDb, config: ConfigLoader, publisher: Publisher) -> Self {
        Self {
            db,
            config,
            publisher,
        }
    }
}

impl Processor<CronTick> for PurgeDeletedSubjects {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, tick: CronTick) -> Result<(), Error> {
        let config = self
            .config
            .process(LoadConfig::<MembershipConfig>::new())
            .await?;
        let delay = Duration::from_secs(u64::from(config.purge_after_days) * DAY_SECS);
        let Some(deleted_before) = tick.fired_at.checked_sub(delay).and_then(utc) else {
            return Ok(());
        };
        let purged = committed(
            self.db
                .process(Transaction(PurgeFlow::Start(deleted_before)))
                .await,
        )?;
        if purged.members.is_empty() && purged.service_accounts.is_empty() {
            return Ok(());
        }
        tracing::info!(
            members = purged.members.len(),
            service_accounts = purged.service_accounts.len(),
            "purged deleted subjects"
        );
        self.publisher
            .publish_batch(
                purged
                    .members
                    .iter()
                    .map(|id| MemberPurged { member_id: id.0 }),
            )
            .await?;
        self.publisher
            .publish_batch(
                purged
                    .service_accounts
                    .iter()
                    .map(|id| ServiceAccountPurged {
                        service_account_id: id.0,
                    }),
            )
            .await?;
        Ok(())
    }
}

impl CronJob for PurgeDeletedSubjects {
    const INTERVAL: CronJobInterval = CronJobInterval::AtLeast(Duration::from_secs(3600));
}

/// What one run purged.
#[derive(Debug)]
struct Purged {
    members: Vec<SubjectId>,
    service_accounts: Vec<SubjectId>,
}

enum PurgeFlow {
    Start(PrimitiveDateTime),
    End(TxEnd<PurgeFlow>),
}

tx_effect! {
    enum PurgeEffect {
        write SubjectEntity,
        write MemberEntity,
        write ServiceAccountEntity,
        write ContactAddressEntity,
        write GroupMembershipEntity,
        write OrganizationRoleGrantEntity,
        write GroupRoleGrantEntity,
        write InvitationEntity,
        write InvitationTreeEntity,
        write JoinRequestEntity,
    }
}

impl From<TxEnd<PurgeFlow>> for PurgeFlow {
    fn from(end: TxEnd<PurgeFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for PurgeFlow {
    type Capability = PurgeEffect;
    type Database = Postgres;
    type Commit = Purged;
    type Abort = Error;
    type Report = AuthzReport;

    async fn step(tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let deleted_before = match state {
            Self::Start(deleted_before) => deleted_before,
            end @ Self::End(_) => return tx.end(end).await,
        };
        let (tx, members) = tx.run(PurgeDeletedMembers { deleted_before }).await;
        let members = match members {
            Ok(members) => members,
            Err(error) => return tx.end(Self::End(rollback(error.into()))).await,
        };
        let (tx, service_accounts) = tx.run(PurgeDeletedServiceAccounts { deleted_before }).await;
        let service_accounts = match service_accounts {
            Ok(service_accounts) => service_accounts,
            Err(error) => return tx.end(Self::End(rollback(error.into()))).await,
        };
        let end = TxEnd::Commit {
            report: AuthzReport {
                subjects: members.iter().chain(&service_accounts).copied().collect(),
                groups: Vec::new(),
                resources: Vec::new(),
            },
            output: Purged {
                members,
                service_accounts,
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

/// Every replica runs it without a lock: concurrent runs skip the members
/// another one holds, so each member is purged and announced once.
pub struct PurgeUnenrolledMembers {
    db: MembershipDb,
    config: ConfigLoader,
    publisher: Publisher,
}

impl PurgeUnenrolledMembers {
    pub const fn new(db: MembershipDb, config: ConfigLoader, publisher: Publisher) -> Self {
        Self {
            db,
            config,
            publisher,
        }
    }
}

impl Processor<CronTick> for PurgeUnenrolledMembers {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, tick: CronTick) -> Result<(), Error> {
        let config = self
            .config
            .process(LoadConfig::<InvitationConfig>::new())
            .await?;
        let window =
            Duration::from_secs(u64::from(config.enrolment_hours).saturating_mul(HOUR_SECS));
        let (Some(now), Some(created_before)) = (
            utc(tick.fired_at),
            tick.fired_at.checked_sub(window).and_then(utc),
        ) else {
            return Ok(());
        };
        let purged = committed(
            self.db
                .process(Transaction(UnenrolledFlow::Start(
                    DeleteUnenrolledMembers {
                        created_before,
                        now,
                    },
                )))
                .await,
        )?;
        if purged.is_empty() {
            return Ok(());
        }
        tracing::info!(
            members = purged.len(),
            "purged members who never finished enrolment"
        );
        self.publisher
            .publish_batch(purged.iter().map(|id| MemberPurged { member_id: id.0 }))
            .await?;
        Ok(())
    }
}

impl CronJob for PurgeUnenrolledMembers {
    const INTERVAL: CronJobInterval = CronJobInterval::AtLeast(Duration::from_secs(3600));
}

enum UnenrolledFlow {
    Start(DeleteUnenrolledMembers),
    End(TxEnd<UnenrolledFlow>),
}

tx_effect! {
    enum UnenrolledEffect {
        write SubjectEntity,
        write MemberEntity,
        write ContactAddressEntity,
        write GroupMembershipEntity,
        write OrganizationRoleGrantEntity,
        write GroupRoleGrantEntity,
        write InvitationEntity,
        write InvitationTreeEntity,
    }
}

impl From<TxEnd<UnenrolledFlow>> for UnenrolledFlow {
    fn from(end: TxEnd<UnenrolledFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for UnenrolledFlow {
    type Capability = UnenrolledEffect;
    type Database = Postgres;
    type Commit = Vec<SubjectId>;
    type Abort = Error;
    type Report = AuthzReport;

    async fn step(tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let query = match state {
            Self::Start(query) => query,
            end @ Self::End(_) => return tx.end(end).await,
        };
        let (tx, members) = tx.run(query).await;
        let end = match members {
            Ok(members) => TxEnd::Commit {
                report: AuthzReport {
                    subjects: members.clone(),
                    groups: Vec::new(),
                    resources: Vec::new(),
                },
                output: members,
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
