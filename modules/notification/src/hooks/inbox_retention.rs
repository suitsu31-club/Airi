//! Deletes old inbox items.
//!
//! An item is kept for `delete_items_older_than` seconds after it was
//! stored, read or not. Its delivery row stays, so the notice is not
//! delivered again.

use crate::config::InboxConfig;
use crate::entities::db::inbox_item::DeleteInboxItemsBefore;
use crate::utils::time::utc_secs_before;
use base::Error;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use std::time::Duration;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::{CronJob, CronJobInterval, CronTick};

/// Every replica runs it; deleting an item that is already gone changes
/// nothing, so concurrent runs are harmless.
pub struct DeleteOldInboxItems {
    db: Db<PgSource, ReadWrite>,
    config: ConfigLoader,
}

impl DeleteOldInboxItems {
    pub const fn new(db: Db<PgSource, ReadWrite>, config: ConfigLoader) -> Self {
        Self { db, config }
    }
}

impl Processor<CronTick> for DeleteOldInboxItems {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, tick: CronTick) -> Result<(), Error> {
        let config = self
            .config
            .process(LoadConfig::<InboxConfig>::new())
            .await?;
        let Some(created_before) = utc_secs_before(tick.fired_at, config.delete_items_older_than)
        else {
            return Ok(());
        };
        let deleted = self
            .db
            .process(DeleteInboxItemsBefore { created_before })
            .await?;
        if deleted > 0 {
            tracing::info!(deleted, "deleted old inbox items");
        }
        Ok(())
    }
}

impl CronJob for DeleteOldInboxItems {
    const INTERVAL: CronJobInterval = CronJobInterval::AtLeast(Duration::from_secs(60 * 60));
}
