//! Deletes the rendered messages of old deliveries.
//!
//! Messages carry sign-in links and personal text, so they are kept only for
//! `delete_message_older_than` seconds after the delivery was created. The
//! rest of the row (kind, recipient, channel, status) stays as the delivery
//! record, and its key keeps the occurrence from being delivered again.

use crate::config::DeliveryConfig;
use crate::entities::db::delivery::DeleteDeliveryMessagesBefore;
use crate::utils::time::utc_secs_before;
use base::Error;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use std::time::Duration;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::{CronJob, CronJobInterval, CronTick};

/// Every replica runs it; deleting a message that is already gone changes
/// nothing, so concurrent runs are harmless.
pub struct DeleteOldDeliveryMessages {
    db: Db<PgSource, ReadWrite>,
    config: ConfigLoader,
}

impl DeleteOldDeliveryMessages {
    pub const fn new(db: Db<PgSource, ReadWrite>, config: ConfigLoader) -> Self {
        Self { db, config }
    }
}

impl Processor<CronTick> for DeleteOldDeliveryMessages {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, tick: CronTick) -> Result<(), Error> {
        let config = self
            .config
            .process(LoadConfig::<DeliveryConfig>::new())
            .await?;
        let Some(created_before) = utc_secs_before(tick.fired_at, config.delete_message_older_than)
        else {
            return Ok(());
        };
        let deleted = self
            .db
            .process(DeleteDeliveryMessagesBefore { created_before })
            .await?;
        if deleted > 0 {
            tracing::info!(deleted, "deleted the rendered messages of old deliveries");
        }
        Ok(())
    }
}

impl CronJob for DeleteOldDeliveryMessages {
    const INTERVAL: CronJobInterval = CronJobInterval::AtLeast(Duration::from_secs(60 * 60));
}
