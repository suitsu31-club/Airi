//! `connection.webhook_endpoint_disabled`: failing deliveries disabled a
//! webhook endpoint, for those who may manage webhook endpoints
//! (`connection`'s `WebhookEndpointDisabled`).

use crate::services::channel::ChannelKey;
use crate::services::email::{EMAIL, EmailKind};
use crate::services::inbox::{INBOX, InboxKind};
use crate::services::kind::{Category, Identity, NotificationKind};
use crate::utils::time::utc_minute_before;
use uuid::Uuid;

/// Tells an administrator that a webhook endpoint was disabled, and why its
/// last delivery attempt failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookEndpointDisabled {
    pub endpoint_id: Uuid,
    pub url: String,
    /// When it was disabled, in Unix milliseconds.
    pub disabled_at_ms: i64,
    /// The minute it was disabled in, as `YYYY-MM-DD HH:MM UTC`.
    pub disabled_at: String,
    pub last_error: String,
}

impl WebhookEndpointDisabled {
    /// `None` when `disabled_at_ms` is outside the dates `time` represents.
    pub fn new(
        endpoint_id: Uuid,
        url: String,
        disabled_at_ms: i64,
        last_error: String,
    ) -> Option<Self> {
        Some(Self {
            endpoint_id,
            url,
            disabled_at_ms,
            disabled_at: utc_minute_before(disabled_at_ms)?,
            last_error,
        })
    }
}

impl NotificationKind for WebhookEndpointDisabled {
    const KEY: &'static str = "connection.webhook_endpoint_disabled";
    const CATEGORY: Category = Category::Administration;
    const MANDATORY: bool = false;
    const DEFAULT_CHANNELS: &'static [ChannelKey] = &[EMAIL, INBOX];

    fn identity(&self, identity: &mut Identity) {
        identity
            .push_uuid(self.endpoint_id)
            .push_i64(self.disabled_at_ms);
    }
}

crate::email_templates!(WebhookEndpointDisabled {
    En => ("webhook_endpoint_disabled/en/email_subject.txt", "webhook_endpoint_disabled/en/email.html"),
    Ja => ("webhook_endpoint_disabled/ja/email_subject.txt", "webhook_endpoint_disabled/ja/email.html"),
});

impl EmailKind for WebhookEndpointDisabled {}

crate::inbox_templates!(WebhookEndpointDisabled {
    En => ("webhook_endpoint_disabled/en/inbox_title.txt", "webhook_endpoint_disabled/en/inbox_body.txt"),
    Ja => ("webhook_endpoint_disabled/ja/inbox_title.txt", "webhook_endpoint_disabled/ja/inbox_body.txt"),
});

impl InboxKind for WebhookEndpointDisabled {}
