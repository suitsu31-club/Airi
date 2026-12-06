//! `WebhookService`: outbound lifecycle webhooks under the
//! [Standard Webhooks] scheme.
//!
//! An administrator registers an endpoint with a URL and the event types it
//! wants ([`payload::EVENT_TYPES`]); the server generates its secret, shows
//! it once (on create and on rotate) and stores it encrypted with the key of
//! the deployment's secrets at rest (`MAILER_SECRET_KEY`), bound to the
//! endpoint's ID.
//!
//! The hooks queue one delivery per subscribed endpoint for each event
//! ([`EnqueueWebhookEvent`]); the dispatcher ([`DispatchDueWebhooks`]) sends
//! the due ones and retries a failure on the Standard Webhooks schedule
//! ([`crate::utils::webhook::next_state`]). A delivery that exhausts its
//! attempts disables its endpoint, fails the endpoint's other pending
//! deliveries, and publishes
//! [`WebhookEndpointDisabled`](crate::events::webhook::WebhookEndpointDisabled).
//!
//! [Standard Webhooks]: https://www.standardwebhooks.com/

pub mod client;
pub mod payload;

use crate::config::WebhookConfig;
use crate::entities::db::webhook_delivery::{
    ClaimDueWebhookDeliveries, ClaimedDelivery,
    DeleteOldWebhookDeliveries as DeleteOldDeliveryRows, DeliveryStatus, EnqueueWebhookDeliveries,
    FailPendingWebhookDeliveries, InsertWebhookTestDelivery,
    ListWebhookDeliveries as ListDeliveryRows, RecordWebhookAttempt, WebhookDeliveryEntity,
};
use crate::entities::db::webhook_endpoint::{
    DeleteWebhookEndpoint as DeleteEndpointRow, DisableWebhookEndpoint, FindWebhookEndpoint,
    InsertWebhookEndpoint, ListWebhookEndpoints as ListEndpointRows, SetWebhookSecret,
    UpdateWebhookEndpoint as UpdateEndpointRow, WebhookEndpointEntity, WebhookEndpointId,
    WebhookSecret,
};
use crate::events::webhook::WebhookEndpointDisabled;
use crate::permissions::{ReadWebhooks, WriteWebhooks};
use crate::services::now_utc;
use crate::utils::time::unix_ms;
use crate::utils::webhook::{
    NextState, check_target, generate_secret, next_state, secret_key, truncate_error,
};
use anyhow::anyhow;
use base::Error;
use base::services::config::{ConfigLoader, LoadConfig};
use client::{Attempt, WebhookClient};
use kanau::processor::Processor;
use membership::services::access::{Allowed, Guard};
use membership::services::page::{Page, PageRequest};
use payload::{EVENT_TYPES, TEST_EVENT_TYPE, envelope, event_types};
use rebac::Organization;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use time::PrimitiveDateTime;
use tokio::task::JoinSet;
use type_safe_data::encryption::Key256;
use url::Url;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::iggy::Publisher;
use zeroize::Zeroizing;

/// The caller may read the endpoints and their logs:
/// `connection.webhooks.read`.
pub type ReadWebhooksGuard = Guard<Organization, Allowed<ReadWebhooks, Organization>>;
/// The caller may change them: `connection.webhooks.write`.
pub type WriteWebhooksGuard = Guard<Organization, Allowed<WriteWebhooks, Organization>>;

/// The longest endpoint URL, in bytes.
const MAX_URL_LEN: usize = 2048;
/// How long a claimed delivery stays claimed: longer than any attempt.
const CLAIM_LEASE: Duration = Duration::from_secs(60);
/// The most deliveries one dispatch sends.
const CLAIM_LIMIT: i64 = 50;
/// Why the pending deliveries of a disabled endpoint failed.
const ENDPOINT_DISABLED: &str = "the endpoint was disabled";
/// Why a delivery failed when its endpoint's secret is unusable.
const SECRET_UNUSABLE: &str = "the endpoint's secret does not decrypt";

/// Registers webhook endpoints and delivers events to them.
#[derive(Clone)]
pub struct WebhookService {
    db: Db<PgSource, ReadWrite>,
    publisher: Publisher,
    config: ConfigLoader,
    client: WebhookClient,
    secret_key: Option<Arc<Key256>>,
}

impl WebhookService {
    /// `secret_key` is `MAILER_SECRET_KEY`; `None` while it is unset, which
    /// refuses to store a secret or to deliver.
    pub const fn new(
        db: Db<PgSource, ReadWrite>,
        publisher: Publisher,
        config: ConfigLoader,
        client: WebhookClient,
        secret_key: Option<Arc<Key256>>,
    ) -> Self {
        Self {
            db,
            publisher,
            config,
            client,
            secret_key,
        }
    }
}

/// An endpoint as administrators see it: without its secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointView {
    pub id: WebhookEndpointId,
    pub url: String,
    pub event_types: Vec<String>,
    pub enabled: bool,
    /// UTC; when failing deliveries disabled it, while it stays disabled.
    pub disabled_at: Option<PrimitiveDateTime>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC.
    pub updated_at: PrimitiveDateTime,
}

impl From<WebhookEndpointEntity> for EndpointView {
    fn from(row: WebhookEndpointEntity) -> Self {
        Self {
            id: row.id,
            url: row.url,
            event_types: row.event_types,
            enabled: row.enabled,
            disabled_at: row.disabled_at,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

/// An endpoint just registered, and its secret, shown only here.
#[derive(Debug)]
pub struct CreatedEndpoint {
    pub endpoint: EndpointView,
    pub secret: Zeroizing<String>,
}

/// Every event type an endpoint can subscribe to.
#[derive(Debug)]
pub struct ListWebhookEventTypes {
    pub guard: ReadWebhooksGuard,
}

/// Every endpoint, oldest first.
#[derive(Debug)]
pub struct ListWebhookEndpoints {
    pub guard: ReadWebhooksGuard,
}

/// Endpoint `id`; `NotFound` for an unknown one.
#[derive(Debug)]
pub struct GetWebhookEndpoint {
    pub guard: ReadWebhooksGuard,
    pub id: WebhookEndpointId,
}

/// Register an enabled endpoint with a fresh secret. `InvalidInput` for a
/// URL longer than 2048 bytes or one [`check_target`] refuses, and for event
/// types [`event_types`] refuses.
#[derive(Debug)]
pub struct CreateWebhookEndpoint {
    pub guard: WriteWebhooksGuard,
    pub url: String,
    pub event_types: Vec<String>,
}

/// Change endpoint `id`, checked as [`CreateWebhookEndpoint`] is; its secret
/// stays. Disabling it fails its pending deliveries; enabling it clears
/// `disabled_at`. `NotFound` for an unknown one.
#[derive(Debug)]
pub struct UpdateWebhookEndpoint {
    pub guard: WriteWebhooksGuard,
    pub id: WebhookEndpointId,
    pub url: String,
    pub event_types: Vec<String>,
    pub enabled: bool,
}

/// Delete endpoint `id` with its deliveries; `NotFound` for an unknown one.
#[derive(Debug)]
pub struct DeleteWebhookEndpoint {
    pub guard: WriteWebhooksGuard,
    pub id: WebhookEndpointId,
}

/// Give endpoint `id` a fresh secret, shown only here; the old one stops
/// at once. `NotFound` for an unknown one.
#[derive(Debug)]
pub struct RotateWebhookSecret {
    pub guard: WriteWebhooksGuard,
    pub id: WebhookEndpointId,
}

/// Send endpoint `id` one `webhook.test` delivery now, even while it is
/// disabled, and log it. Never retried, and never changes whether the
/// endpoint is enabled. `NotFound` for an unknown one.
#[derive(Debug)]
pub struct SendTestWebhook {
    pub guard: WriteWebhooksGuard,
    pub id: WebhookEndpointId,
}

/// One page of endpoint `endpoint_id`'s delivery log, newest first.
/// `NotFound` for an unknown endpoint.
#[derive(Debug)]
pub struct ListWebhookDeliveries {
    pub guard: ReadWebhooksGuard,
    pub endpoint_id: WebhookEndpointId,
    pub page: PageRequest,
}

/// Queue an event for every enabled endpoint subscribed to `event_type`,
/// under a fresh event ID. The number of deliveries queued. Unguarded: for
/// the hooks.
#[derive(Debug)]
pub struct EnqueueWebhookEvent {
    pub event_type: &'static str,
    pub data: Value,
}

/// Send the deliveries due at `now`, up to 50, and settle each. The number
/// of deliveries attempted. Unguarded: for the hooks.
#[derive(Debug, Clone, Copy)]
pub struct DispatchDueWebhooks {
    /// UTC.
    pub now: PrimitiveDateTime,
}

/// Delete the finished deliveries older than `@connection/webhook`
/// `delete_deliveries_older_than` at `now`. The number deleted. Unguarded:
/// for the hooks.
#[derive(Debug, Clone, Copy)]
pub struct DeleteOldWebhookDeliveries {
    /// UTC.
    pub now: PrimitiveDateTime,
}

/// What settling an attempt needs to know about its delivery.
#[derive(Debug, Clone, Copy)]
struct Sent {
    endpoint_id: WebhookEndpointId,
    event_id: Uuid,
    /// The attempts made before this one.
    attempts: i32,
}

impl WebhookService {
    fn key(&self) -> Result<&Key256, Error> {
        self.secret_key.as_deref().ok_or_else(|| {
            Error::BusinessPanic(anyhow!(
                "MAILER_SECRET_KEY is unset; it is needed to store webhook secrets"
            ))
        })
    }

    async fn load_config(&self) -> Result<WebhookConfig, Error> {
        self.config
            .process(LoadConfig::<WebhookConfig>::new())
            .await
    }

    /// `url` in its normal form, if it may be a target.
    async fn checked_url(&self, url: &str) -> Result<String, Error> {
        let allow_private = self.load_config().await?.allow_private_targets;
        let url = Url::parse(url).map_err(|_| Error::InvalidInput)?;
        check_target(&url, allow_private).map_err(|_| Error::InvalidInput)?;
        let url = String::from(url);
        if url.len() > MAX_URL_LEN {
            return Err(Error::InvalidInput);
        }
        Ok(url)
    }

    /// A fresh secret for endpoint `id`, and its ciphertext.
    fn new_secret(
        &self,
        id: WebhookEndpointId,
    ) -> Result<(Zeroizing<String>, WebhookSecret), Error> {
        let secret = generate_secret();
        let encrypted = WebhookSecret::encrypt(self.key()?, &secret, &id.secret_associated_data())
            .map_err(|error| Error::Io(error.into()))?;
        Ok((secret, encrypted))
    }

    async fn find(&self, id: WebhookEndpointId) -> Result<WebhookEndpointEntity, Error> {
        self.db
            .process(FindWebhookEndpoint { id })
            .await?
            .ok_or(Error::NotFound)
    }

    /// Record attempt `attempt` of `sent`, made at `now`, and disable the
    /// endpoint when the delivery ran out of attempts.
    async fn settle(
        &self,
        now: PrimitiveDateTime,
        sent: Sent,
        attempt: Attempt,
    ) -> Result<(), Error> {
        let attempts_after = u32::try_from(sent.attempts).unwrap_or(0).saturating_add(1);
        let next = next_state(attempts_after, attempt.error.is_none());
        let (status, next_attempt_at) = match next {
            NextState::Delivered => (DeliveryStatus::Delivered, None),
            NextState::Failed => (DeliveryStatus::Failed, None),
            NextState::Retry(delay) => {
                let jitter = Duration::from_secs(rand::random_range(0..=delay.as_secs() / 10));
                let wait = time::Duration::try_from(delay.saturating_add(jitter))
                    .map_err(|error| Error::Io(error.into()))?;
                let at = now
                    .checked_add(wait)
                    .ok_or_else(|| Error::Io(anyhow!("time out of range")))?;
                (DeliveryStatus::Pending, Some(at))
            }
        };
        let error = attempt.error.as_deref().map(truncate_error);
        self.db
            .process(RecordWebhookAttempt {
                endpoint_id: sent.endpoint_id,
                event_id: sent.event_id,
                status,
                next_attempt_at,
                at: now,
                response_status: attempt.response_status.map(i32::from),
                duration_ms: i32::try_from(attempt.duration.as_millis()).unwrap_or(i32::MAX),
                error: error.clone(),
            })
            .await?;
        if next != NextState::Failed {
            return Ok(());
        }
        let disabled = self
            .db
            .process(DisableWebhookEndpoint {
                id: sent.endpoint_id,
                at: now,
            })
            .await?;
        if let Some(url) = disabled {
            self.publisher
                .publish(WebhookEndpointDisabled {
                    endpoint_id: sent.endpoint_id.0,
                    url,
                    disabled_at_ms: unix_ms(now),
                    last_error: error.unwrap_or_default(),
                })
                .await?;
            self.db
                .process(FailPendingWebhookDeliveries {
                    endpoint_id: sent.endpoint_id,
                    error: ENDPOINT_DISABLED,
                })
                .await?;
        }
        Ok(())
    }
}

/// The HMAC key of endpoint `id`'s encrypted secret, decrypted with `key`.
fn endpoint_key(
    key: &Key256,
    id: WebhookEndpointId,
    secret: &WebhookSecret,
) -> Option<Zeroizing<Vec<u8>>> {
    let secret = secret.decrypt(key, &id.secret_associated_data()).ok()?;
    secret_key(&secret)
}

impl Processor<ListWebhookEventTypes> for WebhookService {
    type Output = &'static [&'static str];
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: ListWebhookEventTypes) -> Result<&'static [&'static str], Error> {
        Ok(EVENT_TYPES)
    }
}

impl Processor<ListWebhookEndpoints> for WebhookService {
    type Output = Vec<EndpointView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: ListWebhookEndpoints) -> Result<Vec<EndpointView>, Error> {
        let rows = self.db.process(ListEndpointRows).await?;
        Ok(rows.into_iter().map(EndpointView::from).collect())
    }
}

impl Processor<GetWebhookEndpoint> for WebhookService {
    type Output = EndpointView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: GetWebhookEndpoint) -> Result<EndpointView, Error> {
        Ok(self.find(input.id).await?.into())
    }
}

impl Processor<CreateWebhookEndpoint> for WebhookService {
    type Output = CreatedEndpoint;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: CreateWebhookEndpoint) -> Result<CreatedEndpoint, Error> {
        let url = self.checked_url(&input.url).await?;
        let event_types = event_types(input.event_types)?;
        // The secret is bound to the ID, so it exists before the row.
        let id = WebhookEndpointId::generate();
        let (secret, encrypted) = self.new_secret(id)?;
        let row = self
            .db
            .process(InsertWebhookEndpoint {
                id,
                url,
                secret: encrypted,
                event_types,
                at: now_utc()?,
            })
            .await?;
        Ok(CreatedEndpoint {
            endpoint: row.into(),
            secret,
        })
    }
}

impl Processor<UpdateWebhookEndpoint> for WebhookService {
    type Output = EndpointView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: UpdateWebhookEndpoint) -> Result<EndpointView, Error> {
        let url = self.checked_url(&input.url).await?;
        let event_types = event_types(input.event_types)?;
        let row = self
            .db
            .process(UpdateEndpointRow {
                id: input.id,
                url,
                event_types,
                enabled: input.enabled,
                at: now_utc()?,
            })
            .await?
            .ok_or(Error::NotFound)?;
        if !input.enabled {
            self.db
                .process(FailPendingWebhookDeliveries {
                    endpoint_id: input.id,
                    error: ENDPOINT_DISABLED,
                })
                .await?;
        }
        Ok(row.into())
    }
}

impl Processor<DeleteWebhookEndpoint> for WebhookService {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: DeleteWebhookEndpoint) -> Result<(), Error> {
        match self.db.process(DeleteEndpointRow { id: input.id }).await? {
            0 => Err(Error::NotFound),
            _ => Ok(()),
        }
    }
}

impl Processor<RotateWebhookSecret> for WebhookService {
    type Output = Zeroizing<String>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: RotateWebhookSecret) -> Result<Zeroizing<String>, Error> {
        let (secret, encrypted) = self.new_secret(input.id)?;
        let changed = self
            .db
            .process(SetWebhookSecret {
                id: input.id,
                secret: encrypted,
                at: now_utc()?,
            })
            .await?;
        match changed {
            0 => Err(Error::NotFound),
            _ => Ok(secret),
        }
    }
}

impl Processor<SendTestWebhook> for WebhookService {
    type Output = WebhookDeliveryEntity;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: SendTestWebhook) -> Result<WebhookDeliveryEntity, Error> {
        let endpoint = self.find(input.id).await?;
        let key = endpoint_key(self.key()?, endpoint.id, &endpoint.secret_encrypted).ok_or_else(
            || {
                Error::BusinessPanic(anyhow!(
                    "the secret of webhook endpoint {} does not decrypt",
                    endpoint.id.0
                ))
            },
        )?;
        let allow_private = self.load_config().await?.allow_private_targets;
        let at = now_utc()?;
        let event_id = Uuid::now_v7();
        let payload = envelope(
            event_id,
            TEST_EVENT_TYPE,
            at,
            json!({ "endpoint_id": endpoint.id.0 }),
        );
        let attempt = self
            .client
            .send(
                &endpoint.url,
                allow_private,
                &event_id.to_string(),
                payload.clone(),
                &key,
            )
            .await;
        let status = match attempt.error {
            None => DeliveryStatus::Delivered,
            Some(_) => DeliveryStatus::Failed,
        };
        Ok(self
            .db
            .process(InsertWebhookTestDelivery {
                endpoint_id: endpoint.id,
                event_id,
                event_type: TEST_EVENT_TYPE,
                payload,
                status,
                at,
                response_status: attempt.response_status.map(i32::from),
                duration_ms: i32::try_from(attempt.duration.as_millis()).unwrap_or(i32::MAX),
                error: attempt.error.as_deref().map(truncate_error),
            })
            .await?)
    }
}

impl Processor<ListWebhookDeliveries> for WebhookService {
    type Output = Page<WebhookDeliveryEntity>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(
        &self,
        input: ListWebhookDeliveries,
    ) -> Result<Page<WebhookDeliveryEntity>, Error> {
        self.find(input.endpoint_id).await?;
        let rows = self
            .db
            .process(ListDeliveryRows {
                endpoint_id: input.endpoint_id,
                before: input.page.after.unwrap_or(Uuid::max()),
                limit: input.page.limit(),
            })
            .await?;
        Ok(Page::from_rows(&input.page, rows, |delivery| {
            delivery.event_id
        }))
    }
}

impl Processor<EnqueueWebhookEvent> for WebhookService {
    type Output = u64;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: EnqueueWebhookEvent) -> Result<u64, Error> {
        let now = now_utc()?;
        let event_id = Uuid::now_v7();
        Ok(self
            .db
            .process(EnqueueWebhookDeliveries {
                event_id,
                event_type: input.event_type,
                payload: envelope(event_id, input.event_type, now, input.data),
                now,
            })
            .await?)
    }
}

impl Processor<DispatchDueWebhooks> for WebhookService {
    type Output = u64;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: DispatchDueWebhooks) -> Result<u64, Error> {
        let now = input.now;
        let key = self.secret_key.clone().ok_or_else(|| {
            Error::BusinessPanic(anyhow!(
                "MAILER_SECRET_KEY is unset; it is needed to sign webhook deliveries"
            ))
        })?;
        let allow_private = self.load_config().await?.allow_private_targets;
        let lease =
            time::Duration::try_from(CLAIM_LEASE).map_err(|error| Error::Io(error.into()))?;
        let lease_until = now
            .checked_add(lease)
            .ok_or_else(|| Error::Io(anyhow!("time out of range")))?;
        let claimed = self
            .db
            .process(ClaimDueWebhookDeliveries {
                now,
                lease_until,
                limit: CLAIM_LIMIT,
            })
            .await?;

        let mut settled = Vec::with_capacity(claimed.len());
        let mut sending = JoinSet::new();
        for delivery in claimed {
            let ClaimedDelivery {
                endpoint_id,
                event_id,
                payload,
                attempts,
                url,
                secret_encrypted,
            } = delivery;
            let sent = Sent {
                endpoint_id,
                event_id,
                attempts,
            };
            let Some(hmac_key) = endpoint_key(&key, endpoint_id, &secret_encrypted) else {
                settled.push((
                    sent,
                    Attempt {
                        response_status: None,
                        duration: Duration::ZERO,
                        error: Some(SECRET_UNUSABLE.to_owned()),
                    },
                ));
                continue;
            };
            let client = self.client.clone();
            sending.spawn(async move {
                let attempt = client
                    .send(
                        &url,
                        allow_private,
                        &event_id.to_string(),
                        payload,
                        &hmac_key,
                    )
                    .await;
                (sent, attempt)
            });
        }
        while let Some(joined) = sending.join_next().await {
            match joined {
                Ok(result) => settled.push(result),
                // The lease makes the delivery due again.
                Err(error) => tracing::error!(%error, "a webhook delivery task failed"),
            }
        }

        let attempted = u64::try_from(settled.len()).unwrap_or(u64::MAX);
        let mut first_error = None;
        for (sent, attempt) in settled {
            if let Err(error) = self.settle(now, sent, attempt).await {
                tracing::error!(%error, endpoint = %sent.endpoint_id.0, event = %sent.event_id, "could not record a webhook attempt");
                first_error.get_or_insert(error);
            }
        }
        match first_error {
            Some(error) => Err(error),
            None => Ok(attempted),
        }
    }
}

impl Processor<DeleteOldWebhookDeliveries> for WebhookService {
    type Output = u64;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: DeleteOldWebhookDeliveries) -> Result<u64, Error> {
        let config = self.load_config().await?;
        let age =
            time::Duration::try_from(Duration::from_secs(config.delete_deliveries_older_than))
                .map_err(|error| Error::Io(error.into()))?;
        let before = input
            .now
            .checked_sub(age)
            .ok_or_else(|| Error::Io(anyhow!("time out of range")))?;
        Ok(self.db.process(DeleteOldDeliveryRows { before }).await?)
    }
}
