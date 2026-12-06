//! [`ExpireTokenGrantsJob`]: deletes the token grants whose tokens all
//! expired.

use crate::services::token::{ExpireTokenGrants, TokenService};
use crate::utils::time::utc;
use base::Error;
use kanau::processor::Processor;
use std::time::Duration;
use wakuwaku::{CronJob, CronJobInterval, CronTick};

/// Every replica runs it without a lock: the delete is idempotent.
pub struct ExpireTokenGrantsJob {
    tokens: TokenService,
}

impl ExpireTokenGrantsJob {
    pub const fn new(tokens: TokenService) -> Self {
        Self { tokens }
    }
}

impl Processor<CronTick> for ExpireTokenGrantsJob {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, tick: CronTick) -> Result<(), Error> {
        let Some(now) = utc(tick.fired_at) else {
            return Ok(());
        };
        let count = self.tokens.process(ExpireTokenGrants { now }).await?;
        if count > 0 {
            tracing::info!(count, "deleted expired token grants");
        }
        Ok(())
    }
}

impl CronJob for ExpireTokenGrantsJob {
    const INTERVAL: CronJobInterval = CronJobInterval::AtLeast(Duration::from_secs(300));
}
