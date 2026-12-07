//! The Iggy consumer worker: drives each module's event hooks.
//!
//! One consumer per topic: every handler of a topic is registered in the
//! same `iggy_consumer` chain, whose consumer is named after the topic.
//!
//! A topic's partitions are split between the consumer replicas
//! (`CONSUMER_SHARD` of `CONSUMER_SHARDS`), so each partition is consumed by
//! exactly one replica and its offsets are stored under one consumer name.

use super::{Channels, Services};
use crate::dependencies::Dependencies;
use crate::settings::Settings;
use anyhow::{Context, bail};
use auth::events::credential::PasswordChanged;
use auth::events::email_code::EmailCodeIssued;
use auth::events::session::SessionRevoked;
use auth::events::sign_in::IdentifierLocked;
use auth::hooks::member_lifecycle::MemberLifecycleHook;
use auth::services::session::SessionService;
use base::events::audit::AuditRecorded;
use base::hooks::audit::AuditLogger;
use base::hooks::{Both, Ignore};
use connection::events::webhook::WebhookEndpointDisabled;
use connection::hooks::logout::BackChannelLogoutHook;
use connection::hooks::webhook::WebhookFanOut;
use connection::services::webhook::WebhookService;
use example::hooks::member_number::IssueNumberWhenActive;
use example::services::member_number::MemberNumberService;
use mailer::hooks::delivery::DeliverQueuedMail;
use membership::events::grant::{GrantAdded, GrantChanged, GrantExpiring, GrantRemoved};
use membership::events::group::{
    GroupCreated, GroupDeleted, GroupMemberAdded, GroupMemberRemoved, GroupMembershipChanged,
    GroupMoved, GroupUpdated, JoinRequestDecided, JoinRequestSubmitted, MembershipExpiring,
};
use membership::events::invitation::InvitationIssued;
use membership::events::member::{
    MemberActivated, MemberCreated, MemberDeleted, MemberPurged, MemberReinstated, MemberRestored,
    MemberSuspended, MemberUpdated,
};
use membership::services::query::MembershipQueryService;
use notification::hooks::email_code_issued::NotifyEmailCodeIssued;
use notification::hooks::grant_expiring::NotifyGrantExpiring;
use notification::hooks::invitation_issued::NotifyInvitationIssued;
use notification::hooks::join_request_decided::NotifyJoinRequestDecided;
use notification::hooks::join_request_submitted::NotifyJoinRequestSubmitted;
use notification::hooks::membership_expiring::NotifyMembershipExpiring;
use notification::hooks::password_changed::NotifyPasswordChanged;
use notification::hooks::sign_in_locked::NotifySignInLocked;
use notification::hooks::webhook_endpoint_disabled::NotifyWebhookEndpointDisabled;
use notification::services::deliver::NotificationService;
use std::sync::Arc;
use wakuwaku::ServiceCreation;
use wakuwaku::deps::iggy::prelude::{Identifier, IggyClient, TopicClient};
use wakuwaku::iggy::{ConsumerConfig, ConsumerRuntime, Event, PartitionKey};

/// Start one consumer per topic that has partitions for this replica.
pub async fn start(
    services: &Services,
    deps: &Dependencies,
    settings: &Settings,
) -> anyhow::Result<Vec<ConsumerRuntime>> {
    let topics = Topics::new(&deps.iggy, settings)?;
    let mut runtimes = Vec::new();

    // base_audit: `base` writes the audit log.
    if let Some(config) = topics.config::<AuditRecorded>().await? {
        let (_, runtime) = services
            .clone()
            .iggy_consumer::<AuditLogger, AuditRecorded, _>()
            .start(deps.iggy.clone(), config)
            .await?;
        runtimes.push(runtime);
    }

    // mailer
    if let Some(config) = topics
        .config::<mailer::events::outbound::EmailQueued>()
        .await?
    {
        let (_, runtime) = services
            .clone()
            .iggy_consumer::<DeliverQueuedMail, _, _>()
            .start(deps.iggy.clone(), config)
            .await?;
        runtimes.push(runtime);
    }

    // membership_member: `auth` ends a member's sessions when it is suspended
    // or deleted, and `connection` queues every event for the webhook
    // endpoints subscribed to it. The `auth` hook runs first, so a failed
    // webhook queueing only ends the sessions again. `example` gives a member
    // its number once its account is active.
    if let Some(config) = topics.config::<MemberSuspended>().await? {
        let (_, runtime) = services
            .clone()
            .compose_iggy_consumer::<_, MemberSuspended>(|s| {
                Arc::new(Both(
                    MemberLifecycleHook::create_service(s.provide::<SessionService, _>().clone()),
                    WebhookFanOut::create_service(s.provide::<WebhookService, _>().clone()),
                ))
            })
            .compose_iggy_consumer::<_, MemberDeleted>(|s| {
                Arc::new(Both(
                    MemberLifecycleHook::create_service(s.provide::<SessionService, _>().clone()),
                    WebhookFanOut::create_service(s.provide::<WebhookService, _>().clone()),
                ))
            })
            .compose_iggy_consumer::<_, MemberCreated>(|s| {
                Arc::new(Both(
                    IssueNumberWhenActive::new(
                        s.provide::<MemberNumberService, _>().clone(),
                        s.provide::<NotificationService<Channels>, _>().clone(),
                    ),
                    WebhookFanOut::create_service(s.provide::<WebhookService, _>().clone()),
                ))
            })
            .compose_iggy_consumer::<_, MemberActivated>(|s| {
                Arc::new(Both(
                    IssueNumberWhenActive::new(
                        s.provide::<MemberNumberService, _>().clone(),
                        s.provide::<NotificationService<Channels>, _>().clone(),
                    ),
                    WebhookFanOut::create_service(s.provide::<WebhookService, _>().clone()),
                ))
            })
            .iggy_consumer::<WebhookFanOut, MemberUpdated, _>()
            .iggy_consumer::<WebhookFanOut, MemberReinstated, _>()
            .iggy_consumer::<WebhookFanOut, MemberRestored, _>()
            .iggy_consumer::<WebhookFanOut, MemberPurged, _>()
            .start(deps.iggy.clone(), config)
            .await?;
        runtimes.push(runtime);
    }

    // membership_invitation: `notification` mails an individual invitation
    // to the address its creator gave.
    if let Some(config) = topics.config::<InvitationIssued>().await? {
        let (_, runtime) = services
            .clone()
            .iggy_consumer::<NotifyInvitationIssued<Channels>, InvitationIssued, _>()
            .start(deps.iggy.clone(), config)
            .await?;
        runtimes.push(runtime);
    }

    // membership_group: `notification` tells a member whose membership ends
    // soon, the approvers of a join request, and the member how it closed;
    // `connection` queues the membership changes for the webhook endpoints
    // subscribed to them.
    if let Some(config) = topics.config::<MembershipExpiring>().await? {
        let (_, runtime) = services
            .clone()
            .iggy_consumer::<NotifyMembershipExpiring<Channels>, MembershipExpiring, _>()
            .iggy_consumer::<NotifyJoinRequestDecided<Channels>, JoinRequestDecided, _>()
            .compose_iggy_consumer::<_, JoinRequestSubmitted>(|s| {
                Arc::new(NotifyJoinRequestSubmitted::new(
                    s.provide::<NotificationService<Channels>, _>().clone(),
                    s.provide::<MembershipQueryService, _>().clone(),
                ))
            })
            .compose_iggy_consumer::<_, GroupCreated>(|_| Arc::new(Ignore))
            .compose_iggy_consumer::<_, GroupUpdated>(|_| Arc::new(Ignore))
            .compose_iggy_consumer::<_, GroupMoved>(|_| Arc::new(Ignore))
            .compose_iggy_consumer::<_, GroupDeleted>(|_| Arc::new(Ignore))
            .iggy_consumer::<WebhookFanOut, GroupMemberAdded, _>()
            .iggy_consumer::<WebhookFanOut, GroupMembershipChanged, _>()
            .iggy_consumer::<WebhookFanOut, GroupMemberRemoved, _>()
            .start(deps.iggy.clone(), config)
            .await?;
        runtimes.push(runtime);
    }

    // membership_grant: `notification` tells a member whose role ends soon;
    // `connection` queues the grant changes for the webhook endpoints
    // subscribed to them.
    if let Some(config) = topics.config::<GrantExpiring>().await? {
        let (_, runtime) = services
            .clone()
            .iggy_consumer::<NotifyGrantExpiring<Channels>, GrantExpiring, _>()
            .iggy_consumer::<WebhookFanOut, GrantAdded, _>()
            .iggy_consumer::<WebhookFanOut, GrantChanged, _>()
            .iggy_consumer::<WebhookFanOut, GrantRemoved, _>()
            .start(deps.iggy.clone(), config)
            .await?;
        runtimes.push(runtime);
    }

    // auth_sign_in: `notification` tells a member whose identifier was
    // locked.
    if let Some(config) = topics.config::<IdentifierLocked>().await? {
        let (_, runtime) = services
            .clone()
            .iggy_consumer::<NotifySignInLocked<Channels>, IdentifierLocked, _>()
            .start(deps.iggy.clone(), config)
            .await?;
        runtimes.push(runtime);
    }

    // auth_credential: `notification` tells a member who set a password.
    if let Some(config) = topics.config::<PasswordChanged>().await? {
        let (_, runtime) = services
            .clone()
            .iggy_consumer::<NotifyPasswordChanged<Channels>, PasswordChanged, _>()
            .start(deps.iggy.clone(), config)
            .await?;
        runtimes.push(runtime);
    }

    // auth_email_code: `notification` mails a member the code it asked for.
    if let Some(config) = topics.config::<EmailCodeIssued>().await? {
        let (_, runtime) = services
            .clone()
            .iggy_consumer::<NotifyEmailCodeIssued<Channels>, EmailCodeIssued, _>()
            .start(deps.iggy.clone(), config)
            .await?;
        runtimes.push(runtime);
    }

    // auth_session: `connection` sends back-channel logout tokens to the
    // applications a session signed in to.
    if let Some(config) = topics.config::<SessionRevoked>().await? {
        let (_, runtime) = services
            .clone()
            .iggy_consumer::<BackChannelLogoutHook, SessionRevoked, _>()
            .start(deps.iggy.clone(), config)
            .await?;
        runtimes.push(runtime);
    }

    // connection_webhook: `notification` tells the administrators that
    // failing deliveries disabled a webhook endpoint.
    if let Some(config) = topics.config::<WebhookEndpointDisabled>().await? {
        let (_, runtime) = services
            .clone()
            .compose_iggy_consumer::<_, WebhookEndpointDisabled>(|s| {
                Arc::new(NotifyWebhookEndpointDisabled::new(
                    s.provide::<NotificationService<Channels>, _>().clone(),
                    s.provide::<MembershipQueryService, _>().clone(),
                ))
            })
            .start(deps.iggy.clone(), config)
            .await?;
        runtimes.push(runtime);
    }

    tracing::info!(consumers = runtimes.len(), "consumer worker started");
    Ok(runtimes)
}

/// Looks up the partitions of a topic that fall to this replica.
struct Topics<'a> {
    client: &'a IggyClient,
    stream: &'a str,
    shard: u32,
    shards: u32,
}

impl<'a> Topics<'a> {
    fn new(client: &'a IggyClient, settings: &'a Settings) -> anyhow::Result<Self> {
        let (shard, shards) = (settings.consumer_shard, settings.consumer_shards);
        if shard >= shards {
            bail!("CONSUMER_SHARD ({shard}) must be less than CONSUMER_SHARDS ({shards})");
        }
        Ok(Self {
            client,
            stream: &settings.iggy_stream,
            shard,
            shards,
        })
    }

    /// The configuration of the consumer of `E`'s topic, or `None` when no
    /// partition of it falls to this replica.
    async fn config<E: Event>(&self) -> anyhow::Result<Option<ConsumerConfig>> {
        let topic = <E::Key as PartitionKey>::SUPER_PARTITION_NAME.0;
        let details = self
            .client
            .get_topic(&Identifier::named(self.stream)?, &Identifier::named(topic)?)
            .await
            .with_context(|| format!("reading Iggy topic {}/{topic}", self.stream))?
            .with_context(|| {
                format!(
                    "Iggy topic {}/{topic} does not exist; provision it with manage-tool",
                    self.stream
                )
            })?;
        let partitions: Vec<u32> = details
            .partitions
            .iter()
            .map(|partition| partition.id)
            .filter(|id| id.checked_rem(self.shards) == Some(self.shard))
            .collect();
        if partitions.is_empty() {
            tracing::warn!(
                topic,
                "no partition of this topic falls to this consumer shard"
            );
            return Ok(None);
        }
        tracing::info!(topic, ?partitions, "consuming");
        Ok(Some(ConsumerConfig::new(self.stream, topic, partitions)))
    }
}
