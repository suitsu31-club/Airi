//! The join-request job.
//!
//! [`ExpireJoinRequestsJob`] marks `expired` every pending request whose
//! `expires_at` has passed and publishes [`JoinRequestDecided`] with
//! [`JoinRequestOutcome::Expired`] for each; `notification` tells the
//! member. It also deletes the requests that closed more than
//! `keep_closed_days` ago ([`JoinRequestConfig`]). Approving or rejecting
//! already refuses an expired request, so a late run only delays the
//! notice.

use crate::config::JoinRequestConfig;
use crate::entities::db::join_request::{DeleteClosedJoinRequests, ExpireJoinRequests};
use crate::events::group::{JoinRequestDecided, JoinRequestOutcome};
use crate::utils::time::utc;
use base::Error;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use std::time::Duration;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::iggy::Publisher;
use wakuwaku::{CronJob, CronJobInterval, CronTick};

/// Seconds in a day.
const DAY_SECS: u64 = 86_400;

/// Every replica runs it without a lock: concurrent runs close each request
/// once, so each is announced once.
pub struct ExpireJoinRequestsJob {
    db: Db<PgSource, ReadWrite>,
    config: ConfigLoader,
    publisher: Publisher,
}

impl ExpireJoinRequestsJob {
    pub const fn new(
        db: Db<PgSource, ReadWrite>,
        config: ConfigLoader,
        publisher: Publisher,
    ) -> Self {
        Self {
            db,
            config,
            publisher,
        }
    }
}

impl Processor<CronTick> for ExpireJoinRequestsJob {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, tick: CronTick) -> Result<(), Error> {
        let Some(now) = utc(tick.fired_at) else {
            return Ok(());
        };
        let expired = self.db.process(ExpireJoinRequests { now }).await?;
        if !expired.is_empty() {
            tracing::info!(requests = expired.len(), "expired join requests");
            self.publisher
                .publish_batch(expired.into_iter().map(|request| JoinRequestDecided {
                    request_id: request.id,
                    group_id: request.group_id.0,
                    group_name: request.group_name,
                    member_id: request.member_id.0,
                    outcome: JoinRequestOutcome::Expired,
                }))
                .await?;
        }
        let config = self
            .config
            .process(LoadConfig::<JoinRequestConfig>::new())
            .await?;
        let keep =
            Duration::from_secs(u64::from(config.keep_closed_days.max(1)).saturating_mul(DAY_SECS));
        if let Some(closed_before) = tick.fired_at.checked_sub(keep).and_then(utc) {
            let deleted = self
                .db
                .process(DeleteClosedJoinRequests { closed_before })
                .await?;
            if deleted > 0 {
                tracing::info!(requests = deleted, "deleted closed join requests");
            }
        }
        Ok(())
    }
}

impl CronJob for ExpireJoinRequestsJob {
    const INTERVAL: CronJobInterval = CronJobInterval::AtLeast(Duration::from_secs(60));
}
