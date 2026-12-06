//! Outbound webhooks in the background: [`WebhookFanOut`] queues a delivery
//! for each `membership` event an endpoint subscribed to,
//! [`DispatchWebhooksJob`] sends the due ones, and
//! [`DeleteOldWebhookDeliveriesJob`] trims the delivery log.
//!
//! Delivery is at least once. A redelivered source event may be queued again
//! under a new event ID, since source events carry no ID of their own; the
//! retries of one delivery keep its ID, so receivers deduplicate on
//! `webhook-id`.

use crate::services::webhook::payload::WebhookPayload;
use crate::services::webhook::{
    DeleteOldWebhookDeliveries, DispatchDueWebhooks, EnqueueWebhookEvent, WebhookService,
};
use crate::utils::time::utc;
use base::Error;
use kanau::processor::Processor;
use std::num::NonZeroUsize;
use std::time::Duration;
use wakuwaku::iggy::error::HandleError;
use wakuwaku::iggy::{Event, EventHandler};
use wakuwaku::{CronJob, CronJobInterval, CronTick, ServiceCreation};

/// Queues every event it handles for the endpoints subscribed to its type.
pub struct WebhookFanOut {
    webhooks: WebhookService,
}

impl ServiceCreation for WebhookFanOut {
    type Dep = WebhookService;

    fn create_service(webhooks: Self::Dep) -> Self {
        Self { webhooks }
    }
}

impl<E> EventHandler<E> for WebhookFanOut
where
    E: Event,
    E::Target: WebhookPayload + Sync,
{
    const MAX_BATCH: NonZeroUsize = NonZeroUsize::MIN;

    #[tracing::instrument(skip_all, err)]
    async fn handle(&self, run: &[E::Target]) -> Result<(), HandleError> {
        for event in run {
            self.webhooks
                .process(EnqueueWebhookEvent {
                    event_type: <E::Target as WebhookPayload>::TYPE,
                    data: event.data(),
                })
                .await?;
        }
        Ok(())
    }
}

/// Sends the due deliveries. Every replica runs it without a lock: a claim
/// skips the rows another replica is claiming, and leases them.
pub struct DispatchWebhooksJob {
    webhooks: WebhookService,
}

impl DispatchWebhooksJob {
    pub const fn new(webhooks: WebhookService) -> Self {
        Self { webhooks }
    }
}

impl Processor<CronTick> for DispatchWebhooksJob {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, tick: CronTick) -> Result<(), Error> {
        let Some(now) = utc(tick.fired_at) else {
            return Ok(());
        };
        self.webhooks.process(DispatchDueWebhooks { now }).await?;
        Ok(())
    }
}

impl CronJob for DispatchWebhooksJob {
    const INTERVAL: CronJobInterval = CronJobInterval::AtLeast(Duration::from_secs(5));
}

/// Deletes the old finished deliveries. Every replica runs it without a
/// lock: the delete is idempotent.
pub struct DeleteOldWebhookDeliveriesJob {
    webhooks: WebhookService,
}

impl DeleteOldWebhookDeliveriesJob {
    pub const fn new(webhooks: WebhookService) -> Self {
        Self { webhooks }
    }
}

impl Processor<CronTick> for DeleteOldWebhookDeliveriesJob {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, tick: CronTick) -> Result<(), Error> {
        let Some(now) = utc(tick.fired_at) else {
            return Ok(());
        };
        let count = self
            .webhooks
            .process(DeleteOldWebhookDeliveries { now })
            .await?;
        if count > 0 {
            tracing::info!(count, "deleted old webhook deliveries");
        }
        Ok(())
    }
}

impl CronJob for DeleteOldWebhookDeliveriesJob {
    const INTERVAL: CronJobInterval = CronJobInterval::AtLeast(Duration::from_secs(3600));
}
