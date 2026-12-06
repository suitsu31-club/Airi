//! Topic `connection_webhook`: what happened to webhook endpoints.

use super::event;
use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::hash::DefaultHasher;
use uuid::Uuid;
use wakuwaku::iggy::{IggySuperPartitionName, PartitionKey};

/// Routes events of one webhook endpoint (by its ID) to
/// `connection_webhook`. `DefaultHasher` is stable while every publisher
/// uses the pinned toolchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WebhookEndpointKey(pub Uuid);

impl PartitionKey for WebhookEndpointKey {
    type PartitionMerge = DefaultHasher;
    const SUPER_PARTITION_NAME: IggySuperPartitionName =
        IggySuperPartitionName("connection_webhook");
}

/// **Public event**: a delivery to a webhook endpoint exhausted its
/// attempts, so the endpoint was disabled. Published once per disable.
///
/// Published by: `connection` (`WebhookService`, `DispatchDueWebhooks`)
/// Consumed by: `notification` (`NotifyWebhookEndpointDisabled`)
/// Route: topic `connection_webhook`, type tag `1`, keyed by
/// [`WebhookEndpointKey`]
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    RkyvMessageSer,
    RkyvMessageDe,
)]
pub struct WebhookEndpointDisabled {
    pub endpoint_id: Uuid,
    pub url: String,
    /// When it was disabled, in Unix milliseconds.
    pub disabled_at_ms: i64,
    /// Why the last attempt failed.
    pub last_error: String,
}

event!(WebhookEndpointDisabled, 1, WebhookEndpointKey, endpoint_id);
