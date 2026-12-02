//! Deletes the sessions that ran out, and announces them.

use crate::services::session::{ExpireSessions, SessionService};
use base::Error;
use kanau::processor::Processor;
use std::time::Duration;
use wakuwaku::{CronJob, CronJobInterval, CronTick};

/// Every replica runs it without a lock: concurrent deletes hand each row
/// to exactly one replica, so each session is announced once.
pub struct ExpireSessionsJob {
    sessions: SessionService,
}

impl ExpireSessionsJob {
    pub const fn new(sessions: SessionService) -> Self {
        Self { sessions }
    }
}

impl Processor<CronTick> for ExpireSessionsJob {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, tick: CronTick) -> Result<(), Error> {
        let expired = self
            .sessions
            .process(ExpireSessions { now: tick.fired_at })
            .await?;
        if expired > 0 {
            tracing::info!(expired, "deleted the sessions that ran out");
        }
        Ok(())
    }
}

impl CronJob for ExpireSessionsJob {
    const INTERVAL: CronJobInterval = CronJobInterval::AtLeast(Duration::from_secs(300));
}
