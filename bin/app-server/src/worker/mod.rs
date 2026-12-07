//! The workers, and the registry they are built from.
//!
//! [`services`] connects the modules to the shared dependencies once. Each
//! worker clones that registry and registers its own components from it:
//!
//! | Worker       | Registers                                  | File          |
//! |--------------|--------------------------------------------|---------------|
//! | [`grpc`]     | each module's `rpc` servers, per class     | `grpc.rs`     |
//! | [`http`]     | the public HTTP endpoints of `rpc` layers  | `http.rs`     |
//! | [`consumer`] | each module's Iggy event hooks, per topic  | `consumer.rs` |
//! | [`cron`]     | each module's `CronJob`s                   | `cron.rs`     |
//!
//! Adding a module: register its services in [`services`] (and [`Services`]),
//! then add one registration call to each worker it has components for.

pub mod consumer;
pub mod cron;
pub mod grpc;
pub mod http;

use crate::dependencies::Dependencies;
use crate::health_check::HealthCheck;
use crate::settings::Settings;
use anyhow::{Context, anyhow};
use auth::services::audit::AuditService;
use auth::services::authenticate::Authenticator;
use auth::services::email_code::EmailCodeService;
use auth::services::enrolment::EnrolmentService;
use auth::services::passkey::PasskeyService;
use auth::services::password::PasswordService;
use auth::services::secret::ServiceAccountSecretService;
use auth::services::session::SessionService;
use auth::services::settings::SignInSettingsService;
use auth::services::sign_in::SignInService;
use auth::services::totp::TotpService;
use auth::services::upstream::UpstreamService;
use auth::services::upstream::protocol::ProviderClient;
use auth::services::upstream::provider::UpstreamProviderService;
use base::entities::redis::RedisDb;
use base::services::config::{ConfigLoader, ConfigUpdater};
use clap::ValueEnum;
use connection::services::application::ApplicationService;
use connection::services::authorization::AuthorizationService;
use connection::services::authorization_code::AuthorizationCodeService;
use connection::services::backchannel::{BackChannelClient, BackChannelLogoutService};
use connection::services::claims::{ClaimsService, NoExtraClaims};
use connection::services::client_secret::ClientSecretService;
use connection::services::forward_auth::ForwardAuthService;
use connection::services::logout::LogoutService;
use connection::services::oidc_metadata::OidcMetadataService;
use connection::services::portal::PortalService;
use connection::services::saml::SamlMetadataService;
use connection::services::saml_certificate::SamlCertificateService;
use connection::services::saml_slo::SamlLogoutService;
use connection::services::saml_sso::SamlSsoService;
use connection::services::signing_key::SigningKeyService;
use connection::services::token::TokenService;
use connection::services::webhook::WebhookService;
use connection::services::webhook::client::WebhookClient;
use example::services::member_number::MemberNumberService;
use mailer::services::delivery::MailDeliveryService;
use mailer::services::mailer::MailerService;
use mailer::services::manage::MailerManageService;
use mailer::utils::secret_key::secret_key_from_env;
use membership::services::access_rule::{AccessRuleService, ResourceAccessService};
use membership::services::authz_cache::{MembershipDb, membership_db};
use membership::services::group::GroupService;
use membership::services::invitation::InvitationService;
use membership::services::join_request::JoinRequestService;
use membership::services::member::MemberService;
use membership::services::query::MembershipQueryService;
use membership::services::resolver::PermissionResolver;
use membership::services::role::RoleService;
use membership::services::service_account::ServiceAccountService;
use membership::services::site::SiteSettingsService;
use notification::services::channel::ChannelKeys;
use notification::services::deliver::NotificationService;
use notification::services::email::EmailChannel;
use notification::services::inbox::{InboxChannel, InboxService};
use notification::services::mail::MailAdminService;
use notification::services::preference::PreferenceService;
use std::sync::Arc;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use wakuwaku::ServiceBuilder;
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadOnly, ReadWrite};
use wakuwaku::iggy::Publisher;

/// The workers a process runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Mode {
    /// Serve the gRPC listeners, `api` and `edge`.
    Grpc,
    /// Serve the public HTTP listener: the endpoints an external
    /// specification defines (OIDC, …).
    Http,
    /// Consume Iggy events.
    Consumer,
    /// Run cron jobs.
    Cron,
    /// Every worker in one process, for small deployments.
    All,
}

impl Mode {
    const fn runs_grpc(self) -> bool {
        matches!(self, Self::Grpc | Self::All)
    }

    const fn runs_http(self) -> bool {
        matches!(self, Self::Http | Self::All)
    }

    const fn runs_consumer(self) -> bool {
        matches!(self, Self::Consumer | Self::All)
    }

    const fn runs_cron(self) -> bool {
        matches!(self, Self::Cron | Self::All)
    }
}

/// The type of a [`ServiceBuilder`] holding the listed services, most
/// recently registered first.
macro_rules! registry {
    ($first:ty $(,)?) => { ServiceBuilder<$first> };
    ($last:ty, $($earlier:ty),+ $(,)?) => { ServiceBuilder<$last, registry!($($earlier),+)> };
}

/// The channels notices go out on. Add a channel here; every kind then needs
/// `Render` for it.
pub type Channels = (EmailChannel, InboxChannel);

/// What [`services`] registers, most recent first. Keep it in step with the
/// chain there; the compiler rejects any difference.
pub type Services = registry![
    // example
    MemberNumberService,
    // notification
    MailAdminService,
    InboxService,
    PreferenceService,
    NotificationService<Channels>,
    InboxChannel,
    EmailChannel,
    // connection
    WebhookService,
    ForwardAuthService,
    BackChannelLogoutService,
    SamlLogoutService,
    SamlSsoService,
    LogoutService,
    TokenService,
    ClaimsService,
    PortalService,
    AuthorizationService,
    AuthorizationCodeService,
    SamlMetadataService,
    SamlCertificateService,
    OidcMetadataService,
    SigningKeyService,
    ClientSecretService,
    ApplicationService,
    // auth
    SignInSettingsService,
    AuditService,
    UpstreamProviderService,
    UpstreamService,
    EmailCodeService,
    TotpService,
    PasswordService,
    PasskeyService,
    EnrolmentService,
    SignInService,
    Authenticator,
    ServiceAccountSecretService,
    SessionService,
    // membership
    SiteSettingsService,
    JoinRequestService,
    ResourceAccessService,
    AccessRuleService,
    MembershipQueryService,
    InvitationService,
    RoleService,
    GroupService,
    ServiceAccountService,
    MemberService,
    PermissionResolver,
    MembershipDb,
    // mailer
    MailerManageService,
    MailerService,
    MailDeliveryService,
    // base
    ConfigUpdater,
    ConfigLoader,
    // shared dependencies
    Publisher,
    RedisDb<ReadWrite>,
    Db<PgSource, ReadOnly>,
    Db<PgSource, ReadWrite>,
];

/// Build every module's services from the shared dependencies.
pub fn services(deps: &Dependencies) -> anyhow::Result<Services> {
    // The key of every secret stored encrypted: SMTP credentials, upstream
    // client secrets and webhook secrets.
    let secret_key = secret_key_from_env()
        .context("reading MAILER_SECRET_KEY")?
        .map(Arc::new);
    let upstream_client = ProviderClient::new().context("building the upstream HTTP client")?;
    let backchannel_client =
        BackChannelClient::new().context("building the back-channel logout HTTP client")?;
    let webhook_client = WebhookClient::new().context("building the webhook HTTP client")?;

    let services = ServiceBuilder::new(Db::<PgSource, ReadWrite>::new(PgSource::new(
        deps.pg.clone(),
    )))
    .push(Db::<PgSource, ReadOnly>::new(PgSource::new(
        deps.pg_read.clone(),
    )))
    .push(RedisDb::<ReadWrite>::new(RedisSource::new(
        deps.redis.clone(),
    )))
    .push(deps.publisher.clone())
    // base
    .compose_subservice(|s| {
        ConfigLoader::new(
            s.provide::<Db<PgSource, ReadOnly>, _>().clone(),
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        ConfigUpdater::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
        )
    })
    // mailer
    .compose_subservice(|s| {
        MailDeliveryService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            s.provide::<Publisher, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
            secret_key.clone(),
        )
    })
    .compose_subservice(|s| {
        MailerService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            s.provide::<Publisher, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        MailerManageService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            secret_key.clone(),
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<ConfigUpdater, _>().clone(),
        )
    })
    // membership: writes run through the cache-invalidating handle; the
    // resolver reads the primary, so a reload right after an invalidation
    // never caches a replica's stale grants.
    .compose_subservice(|s| {
        membership_db(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        PermissionResolver::new(
            Db::<PgSource, ReadOnly>::new(PgSource::new(deps.pg.clone())),
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        MemberService::new(
            s.provide::<MembershipDb, _>().clone(),
            s.provide::<Publisher, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        ServiceAccountService::new(
            s.provide::<MembershipDb, _>().clone(),
            s.provide::<Publisher, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        GroupService::new(
            s.provide::<MembershipDb, _>().clone(),
            s.provide::<Publisher, _>().clone(),
            s.provide::<PermissionResolver, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        RoleService::new(
            s.provide::<MembershipDb, _>().clone(),
            s.provide::<Publisher, _>().clone(),
            s.provide::<PermissionResolver, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        InvitationService::new(
            s.provide::<MembershipDb, _>().clone(),
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
            s.provide::<Publisher, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<PermissionResolver, _>().clone(),
            s.provide::<GroupService, _>().clone(),
            s.provide::<RoleService, _>().clone(),
        )
    })
    // Reads the primary: hooks look recipients up right after the write
    // that published their event, which a replica may not have yet.
    .compose_subservice(|_| {
        MembershipQueryService::new(Db::<PgSource, ReadOnly>::new(PgSource::new(
            deps.pg.clone(),
        )))
    })
    .compose_subservice(|s| AccessRuleService::new(s.provide::<MembershipDb, _>().clone()))
    .compose_subservice(|s| {
        ResourceAccessService::new(
            s.provide::<MembershipDb, _>().clone(),
            s.provide::<PermissionResolver, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        JoinRequestService::new(
            s.provide::<MembershipDb, _>().clone(),
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
            s.provide::<Publisher, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<PermissionResolver, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        SiteSettingsService::new(
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<ConfigUpdater, _>().clone(),
        )
    })
    // auth
    .compose_subservice(|s| {
        SessionService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
            s.provide::<Publisher, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        ServiceAccountSecretService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
            s.provide::<Publisher, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        Authenticator::new(
            s.provide::<SessionService, _>().clone(),
            s.provide::<ServiceAccountSecretService, _>().clone(),
            s.provide::<PermissionResolver, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        SignInService::new(
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
            s.provide::<Publisher, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<SessionService, _>().clone(),
            s.provide::<MembershipQueryService, _>().clone(),
            s.provide::<PermissionResolver, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        EnrolmentService::new(
            s.provide::<MembershipQueryService, _>().clone(),
            s.provide::<MemberService, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        PasskeyService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<SignInService, _>().clone(),
            s.provide::<MembershipQueryService, _>().clone(),
            s.provide::<EnrolmentService, _>().clone(),
            s.provide::<Publisher, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        PasswordService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<Publisher, _>().clone(),
            s.provide::<SessionService, _>().clone(),
            s.provide::<SignInService, _>().clone(),
            s.provide::<EnrolmentService, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        TotpService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<SignInService, _>().clone(),
            s.provide::<MembershipQueryService, _>().clone(),
            s.provide::<Publisher, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        EmailCodeService::new(
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
            s.provide::<Publisher, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<SignInService, _>().clone(),
            s.provide::<MembershipQueryService, _>().clone(),
            s.provide::<MemberService, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        UpstreamService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<SignInService, _>().clone(),
            s.provide::<MembershipQueryService, _>().clone(),
            s.provide::<EnrolmentService, _>().clone(),
            upstream_client,
            secret_key.clone(),
            s.provide::<Publisher, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        UpstreamProviderService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            secret_key.clone(),
            s.provide::<Publisher, _>().clone(),
        )
    })
    .compose_subservice(|s| AuditService::new(s.provide::<Db<PgSource, ReadOnly>, _>().clone()))
    .compose_subservice(|s| {
        SignInSettingsService::new(
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<ConfigUpdater, _>().clone(),
            s.provide::<MembershipQueryService, _>().clone(),
            s.provide::<PermissionResolver, _>().clone(),
        )
    })
    // connection
    .compose_subservice(|s| {
        ApplicationService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            s.provide::<Publisher, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<ResourceAccessService, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        ClientSecretService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            s.provide::<Publisher, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        SigningKeyService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        OidcMetadataService::new(
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
            s.provide::<SigningKeyService, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        SamlCertificateService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        SamlMetadataService::new(
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
            s.provide::<SamlCertificateService, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        AuthorizationCodeService::new(s.provide::<RedisDb<ReadWrite>, _>().clone())
    })
    .compose_subservice(|s| {
        AuthorizationService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<Authenticator, _>().clone(),
            s.provide::<ResourceAccessService, _>().clone(),
            s.provide::<AuthorizationCodeService, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        PortalService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            s.provide::<ResourceAccessService, _>().clone(),
            s.provide::<Publisher, _>().clone(),
        )
    })
    // Replace `NoExtraClaims` with your own `ExtraClaims` to add claims in
    // code.
    .compose_subservice(|s| {
        ClaimsService::new(
            s.provide::<MembershipQueryService, _>().clone(),
            Arc::new(NoExtraClaims),
        )
    })
    .compose_subservice(|s| {
        TokenService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<ClientSecretService, _>().clone(),
            s.provide::<AuthorizationCodeService, _>().clone(),
            s.provide::<SigningKeyService, _>().clone(),
            s.provide::<Authenticator, _>().clone(),
            s.provide::<SessionService, _>().clone(),
            s.provide::<ResourceAccessService, _>().clone(),
            s.provide::<ClaimsService, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        LogoutService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<SigningKeyService, _>().clone(),
            s.provide::<Authenticator, _>().clone(),
            s.provide::<SessionService, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        SamlSsoService::new(
            s.provide::<Db<PgSource, ReadOnly>, _>().clone(),
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<Authenticator, _>().clone(),
            s.provide::<ResourceAccessService, _>().clone(),
            s.provide::<SamlCertificateService, _>().clone(),
            s.provide::<ClaimsService, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        SamlLogoutService::new(
            s.provide::<Db<PgSource, ReadOnly>, _>().clone(),
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<Authenticator, _>().clone(),
            s.provide::<ResourceAccessService, _>().clone(),
            s.provide::<SamlCertificateService, _>().clone(),
            s.provide::<ClaimsService, _>().clone(),
            s.provide::<SessionService, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        BackChannelLogoutService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<SigningKeyService, _>().clone(),
            backchannel_client,
        )
    })
    .compose_subservice(|s| {
        ForwardAuthService::new(
            s.provide::<Db<PgSource, ReadOnly>, _>().clone(),
            s.provide::<RedisDb<ReadWrite>, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<SessionService, _>().clone(),
            s.provide::<ResourceAccessService, _>().clone(),
            s.provide::<MembershipQueryService, _>().clone(),
        )
    })
    .compose_subservice(|s| {
        WebhookService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            s.provide::<Publisher, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
            webhook_client,
            secret_key,
        )
    })
    // notification
    .compose_subservice(|s| {
        EmailChannel::new(
            s.provide::<MailerService, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
        )
    })
    .compose_subservice(|s| InboxChannel::new(s.provide::<Db<PgSource, ReadWrite>, _>().clone()))
    .compose_subservice(|s| {
        NotificationService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            s.provide::<MembershipQueryService, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
            (
                s.provide::<EmailChannel, _>().clone(),
                s.provide::<InboxChannel, _>().clone(),
            ),
        )
    })
    .compose_subservice(|s| {
        PreferenceService::new(
            s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
            <Channels as ChannelKeys>::KEYS,
        )
    })
    .compose_subservice(|s| InboxService::new(s.provide::<Db<PgSource, ReadWrite>, _>().clone()))
    .compose_subservice(|s| {
        MailAdminService::new(
            s.provide::<MailerManageService, _>().clone(),
            s.provide::<MailerService, _>().clone(),
            s.provide::<MailDeliveryService, _>().clone(),
            s.provide::<ConfigLoader, _>().clone(),
            s.provide::<ConfigUpdater, _>().clone(),
        )
    })
    // example
    .compose_subservice(|s| {
        MemberNumberService::new(s.provide::<Db<PgSource, ReadWrite>, _>().clone())
    });
    Ok(services)
}

/// Start the workers of `settings.mode`, run until `shutdown` is cancelled
/// (or a server fails), then stop them within the shutdown timeout.
pub async fn run(
    settings: &Settings,
    deps: &Dependencies,
    health: &HealthCheck,
    shutdown: CancellationToken,
) -> anyhow::Result<()> {
    let services = services(deps)?;
    let mode = settings.mode;

    let cron = mode.runs_cron().then(|| cron::start(&services));
    let consumers = if mode.runs_consumer() {
        consumer::start(&services, deps, settings).await?
    } else {
        Vec::new()
    };
    let mut servers: JoinSet<anyhow::Result<()>> = JoinSet::new();
    if mode.runs_grpc() {
        servers.spawn(grpc::serve(&services, settings, health, shutdown.clone())?);
    }
    if mode.runs_http() {
        servers.spawn(http::serve(&services, settings, shutdown.clone()).await?);
    }
    tokio::spawn(health.clone().watch(shutdown.clone()));
    tracing::info!(?mode, "workers started");

    // A server only stops by itself when it fails.
    let failure = if servers.is_empty() {
        shutdown.cancelled().await;
        None
    } else {
        tokio::select! {
            () = shutdown.cancelled() => None,
            Some(result) = servers.join_next() => Some(match result {
                Ok(Ok(())) => anyhow!("a server stopped"),
                Ok(Err(error)) => error,
                Err(error) => anyhow::Error::new(error).context("a server task failed"),
            }),
        }
    };
    shutdown.cancel();

    tracing::info!("stopping workers");
    let stop = async {
        let mut stopping = JoinSet::new();
        for runtime in consumers {
            stopping.spawn(runtime.shutdown());
        }
        if let Some(runtime) = cron {
            stopping.spawn(runtime.shutdown());
        }
        // The remaining servers stop through the cancelled token.
        let servers = async {
            let mut first_error = None;
            while let Some(result) = servers.join_next().await {
                let result = match result {
                    Ok(result) => result,
                    Err(error) => Err(anyhow::Error::new(error)),
                };
                if let Err(error) = result
                    && first_error.is_none()
                {
                    first_error = Some(error.context("a server failed to stop"));
                }
            }
            first_error.map_or(Ok(()), Err)
        };
        let (servers, ()) = tokio::join!(servers, async {
            while stopping.join_next().await.is_some() {}
        });
        servers
    };
    let stopped = match tokio::time::timeout(settings.shutdown_timeout(), stop).await {
        Ok(result) => result,
        Err(_) => {
            tracing::warn!(
                timeout = ?settings.shutdown_timeout(),
                "workers did not stop in time; cancelling the work in flight"
            );
            Ok(())
        }
    };
    match failure {
        Some(error) => Err(error),
        None => stopped,
    }
}
