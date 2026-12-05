//! The audit log's writer and its retention job.

use crate::Error;
use crate::config::AuditConfig;
use crate::entities::db::audit_record::{
    AuditRecordEntity, DeleteAuditRecordsBefore, InsertAuditRecords,
};
use crate::events::audit::{AuditRecorded, USER_AGENT_MAX_CHARS, is_action_name};
use crate::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use std::num::NonZeroUsize;
use std::time::{Duration, SystemTime};
use time::{OffsetDateTime, PrimitiveDateTime, UtcOffset};
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::iggy::EventHandler;
use wakuwaku::iggy::error::HandleError;
use wakuwaku::{CronJob, CronJobInterval, CronTick, ServiceCreation};

/// The consumer of `base_audit`: writes each [`AuditRecorded`] to
/// `base.audit_record`. A redelivered record is stored once, by its ID.
pub struct AuditLogger {
    db: Db<PgSource, ReadWrite>,
}

impl ServiceCreation for AuditLogger {
    type Dep = Db<PgSource, ReadWrite>;

    fn create_service(db: Db<PgSource, ReadWrite>) -> Self {
        Self { db }
    }
}

/// `at` in UTC, as the tables store it.
fn utc(at: OffsetDateTime) -> PrimitiveDateTime {
    let at = at.to_offset(UtcOffset::UTC);
    PrimitiveDateTime::new(at.date(), at.time())
}

/// The row of `event`; `None` for one no publisher builds through
/// [`AuditRecord`](crate::events::audit::AuditRecord), which the table
/// would refuse and no retry could fix.
fn row(event: &AuditRecorded) -> Option<AuditRecordEntity> {
    if !is_action_name(&event.action) {
        return None;
    }
    let details = serde_json::from_str::<serde_json::Value>(&event.details)
        .ok()
        .filter(serde_json::Value::is_object)?;
    let occurred_at = OffsetDateTime::UNIX_EPOCH
        .checked_add(time::Duration::milliseconds(event.occurred_at_unix_ms))?;
    Some(AuditRecordEntity {
        id: event.id,
        occurred_at: utc(occurred_at),
        action: event.action.clone(),
        actor: event.actor.map(Into::into),
        credential_id: event.credential.filter(|_| event.actor.is_some()),
        subject: event.subject.map(Into::into),
        flow_id: event.flow,
        ip: event.ip,
        user_agent: event
            .user_agent
            .as_ref()
            .map(|agent| agent.chars().take(USER_AGENT_MAX_CHARS).collect()),
        details,
    })
}

impl EventHandler<AuditRecorded> for AuditLogger {
    const MAX_BATCH: NonZeroUsize = match NonZeroUsize::new(64) {
        Some(max) => max,
        None => NonZeroUsize::MIN,
    };

    #[tracing::instrument(skip_all, err)]
    async fn handle(&self, run: &[AuditRecorded]) -> Result<(), HandleError> {
        let mut records = Vec::with_capacity(run.len());
        for event in run {
            match row(event) {
                Some(record) => records.push(record),
                None => tracing::error!(
                    id = %event.id,
                    action = event.action,
                    "dropped a malformed audit record"
                ),
            }
        }
        if !records.is_empty() {
            self.db
                .process(InsertAuditRecords { records })
                .await
                .map_err(Error::from)?;
        }
        Ok(())
    }
}

/// Deletes the records older than `@base/audit`. Every replica runs it;
/// deleting a record that is already gone changes nothing.
pub struct DeleteOldAuditRecords {
    db: Db<PgSource, ReadWrite>,
    config: ConfigLoader,
}

impl DeleteOldAuditRecords {
    pub const fn new(db: Db<PgSource, ReadWrite>, config: ConfigLoader) -> Self {
        Self { db, config }
    }
}

impl Processor<CronTick> for DeleteOldAuditRecords {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, tick: CronTick) -> Result<(), Error> {
        let config = self
            .config
            .process(LoadConfig::<AuditConfig>::new())
            .await?;
        let keep = Duration::from_secs(u64::from(config.delete_records_older_than));
        let Some(occurred_before) = tick
            .fired_at
            .checked_sub(keep)
            .filter(|before| *before > SystemTime::UNIX_EPOCH)
            .map(|before| utc(before.into()))
        else {
            return Ok(());
        };
        let deleted = self
            .db
            .process(DeleteAuditRecordsBefore { occurred_before })
            .await?;
        if deleted > 0 {
            tracing::info!(deleted, "deleted the audit records past retention");
        }
        Ok(())
    }
}

impl CronJob for DeleteOldAuditRecords {
    const INTERVAL: CronJobInterval = CronJobInterval::AtLeast(Duration::from_secs(60 * 60));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::audit::{AuditAction, AuditRecord};

    fn event() -> AuditRecorded {
        AuditRecord::new(AuditAction::new("base.test.happened"))
            .detail("n", 1)
            .into()
    }

    #[test]
    fn a_built_record_becomes_a_row() {
        let event = event();
        let row = row(&event).unwrap();
        assert_eq!(row.id, event.id);
        assert_eq!(row.details, serde_json::json!({ "n": 1 }));
    }

    #[test]
    fn records_the_table_would_refuse_are_dropped() {
        let bad_action = AuditRecorded {
            action: "Not An Action".to_owned(),
            ..event()
        };
        let not_an_object = AuditRecorded {
            details: "[1]".to_owned(),
            ..event()
        };
        assert!(row(&bad_action).is_none());
        assert!(row(&not_an_object).is_none());
    }
}
