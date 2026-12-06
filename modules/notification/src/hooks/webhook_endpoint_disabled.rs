//! Tells those who may manage webhook endpoints that failing deliveries
//! disabled one.
//!
//! The recipients are looked up when the event is handled
//! (`FindOrganizationPermissionHolders`): the active members who hold root
//! or `connection.webhooks.write`.

use crate::services::channel::ChannelSet;
use crate::services::deliver::{Deliver, NotificationService};
use crate::services::kinds::webhook_endpoint_disabled::WebhookEndpointDisabled;
use anyhow::anyhow;
use base::Error;
use connection::events::webhook::WebhookEndpointDisabled as WebhookEndpointDisabledEvent;
use connection::permissions::WriteWebhooks;
use kanau::processor::Processor;
use membership::services::query::{FindOrganizationPermissionHolders, MembershipQueryService};
use rebac::{PermissionSpec, Subject};
use std::num::NonZeroUsize;
use std::time::SystemTime;
use wakuwaku::iggy::EventHandler;
use wakuwaku::iggy::error::HandleError;

/// Consumer of `connection_webhook`'s [`WebhookEndpointDisabledEvent`].
pub struct NotifyWebhookEndpointDisabled<S> {
    notifier: NotificationService<S>,
    membership: MembershipQueryService,
}

impl<S> NotifyWebhookEndpointDisabled<S> {
    pub const fn new(notifier: NotificationService<S>, membership: MembershipQueryService) -> Self {
        Self {
            notifier,
            membership,
        }
    }
}

impl<S: ChannelSet<WebhookEndpointDisabled>> EventHandler<WebhookEndpointDisabledEvent>
    for NotifyWebhookEndpointDisabled<S>
{
    const MAX_BATCH: NonZeroUsize = NonZeroUsize::MIN;

    #[tracing::instrument(skip_all, err)]
    async fn handle(&self, run: &[WebhookEndpointDisabledEvent]) -> Result<(), HandleError> {
        for event in run {
            let recipients: Vec<Subject> = self
                .membership
                .process(FindOrganizationPermissionHolders {
                    permission: PermissionSpec::of::<WriteWebhooks>().name,
                    now: SystemTime::now(),
                })
                .await?
                .into_iter()
                .map(|holder| Subject::Member(holder.0))
                .collect();
            if recipients.is_empty() {
                tracing::info!(
                    endpoint = %event.endpoint_id,
                    "no administrator to tell about a disabled webhook endpoint"
                );
                continue;
            }
            let kind = WebhookEndpointDisabled::new(
                event.endpoint_id,
                event.url.clone(),
                event.disabled_at_ms,
                event.last_error.clone(),
            )
            .ok_or_else(|| {
                Error::BusinessPanic(anyhow!("a webhook endpoint was disabled out of range"))
            })?;
            self.notifier.process(Deliver { kind, recipients }).await?;
        }
        Ok(())
    }
}
