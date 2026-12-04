//! [`RotateSigningKeysJob`]: rotates the signing keys when it is due.

use crate::entities::redis::signing_key::{ROTATION_LOCK_NAME, SIGNING_KEY_LOCK};
use crate::services::signing_key::{RotateSigningKeys, SigningKeyService};
use crate::utils::time::utc;
use base::Error;
use base::entities::redis::RedisDb;
use kanau::processor::Processor;
use std::time::Duration;
use wakuwaku::entity::ReadWrite;
use wakuwaku::{CronJob, CronJobInterval, CronTick};

/// Every replica runs it; [`SIGNING_KEY_LOCK`] lets one at a time through,
/// and a replica that finds it taken skips the tick.
pub struct RotateSigningKeysJob {
    keys: SigningKeyService,
    redis: RedisDb<ReadWrite>,
}

impl RotateSigningKeysJob {
    pub const fn new(keys: SigningKeyService, redis: RedisDb<ReadWrite>) -> Self {
        Self { keys, redis }
    }
}

impl Processor<CronTick> for RotateSigningKeysJob {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, tick: CronTick) -> Result<(), Error> {
        let Some(now) = utc(tick.fired_at) else {
            return Ok(());
        };
        let Some(token) = self
            .redis
            .process(SIGNING_KEY_LOCK.try_lock(ROTATION_LOCK_NAME))
            .await?
        else {
            return Ok(());
        };
        let rotated = self.keys.process(RotateSigningKeys { now }).await;
        // Release even after a failure, so the next tick need not wait for
        // the TTL.
        let released = self.redis.process(token.release()).await;
        if rotated? {
            tracing::info!("rotated the signing keys");
        }
        released?;
        Ok(())
    }
}

impl CronJob for RotateSigningKeysJob {
    const INTERVAL: CronJobInterval = CronJobInterval::AtLeast(Duration::from_secs(300));
}
