//! The gRPC worker: serves each module's `rpc` servers on two listeners, one
//! per class of service.
//!
//! | Listener | Setting            | Serves                                  | Callable by                             |
//! |----------|--------------------|-----------------------------------------|-----------------------------------------|
//! | `api`    | `GRPC_API_LISTEN`  | `<module>::rpc::api` ([`api_router`])   | any authenticated caller                |
//! | `edge`   | `GRPC_EDGE_LISTEN` | `<module>::rpc::edge` ([`edge_router`]) | the web server, proven by `EDGE_SECRET` |
//!
//! `auth`'s [`AuthLayer`] authenticates every call on both: it turns
//! `authorization: Bearer <credential>` (a session token or a
//! service-account secret) into the `Caller` handlers read. On the api
//! listener a call needs one; on the edge listener it is the end user the
//! web server forwards, and optional.
//!
//! Both serve `grpc.health.v1.Health`, behind the same checks as every
//! other call: on the api listener it needs a credential, on the edge
//! listener the secret, so the web server can check its own configuration
//! with it.

use super::Services;
use crate::health_check::HealthCheck;
use crate::settings::Settings;
use anyhow::Context;
use app_protobuf::auth::api::audit_service_server::AuditServiceServer;
use app_protobuf::auth::api::contact_verification_service_server::ContactVerificationServiceServer;
use app_protobuf::auth::api::enrolment_link_service_server::EnrolmentLinkServiceServer;
use app_protobuf::auth::api::passkey_service_server::PasskeyServiceServer;
use app_protobuf::auth::api::password_service_server::PasswordServiceServer;
use app_protobuf::auth::api::service_account_secret_service_server::ServiceAccountSecretServiceServer;
use app_protobuf::auth::api::session_service_server::SessionServiceServer;
use app_protobuf::auth::api::sign_in_settings_service_server::SignInSettingsServiceServer;
use app_protobuf::auth::api::totp_service_server::TotpServiceServer;
use app_protobuf::auth::api::upstream_identity_service_server::UpstreamIdentityServiceServer;
use app_protobuf::auth::api::upstream_provider_service_server::UpstreamProviderServiceServer;
use app_protobuf::auth::edge::email_code_sign_in_service_server::EmailCodeSignInServiceServer;
use app_protobuf::auth::edge::passkey_sign_in_service_server::PasskeySignInServiceServer;
use app_protobuf::auth::edge::password_sign_in_service_server::PasswordSignInServiceServer;
use app_protobuf::auth::edge::sign_in_service_server::SignInServiceServer;
use app_protobuf::auth::edge::totp_sign_in_service_server::TotpSignInServiceServer;
use app_protobuf::auth::edge::upstream_sign_in_service_server::UpstreamSignInServiceServer;
use app_protobuf::base::edge::site_service_server::SiteServiceServer;
use app_protobuf::connection::api::application_service_server::ApplicationServiceServer;
use app_protobuf::connection::api::portal_service_server::PortalServiceServer;
use app_protobuf::connection::api::saml_certificate_service_server::SamlCertificateServiceServer;
use app_protobuf::connection::api::signing_key_service_server::SigningKeyServiceServer;
use app_protobuf::connection::api::webhook_service_server::WebhookServiceServer;
use app_protobuf::connection::edge::authorization_service_server::AuthorizationServiceServer;
use app_protobuf::connection::edge::forward_auth_service_server::ForwardAuthServiceServer;
use app_protobuf::connection::edge::logout_service_server::LogoutServiceServer;
use app_protobuf::example::api::member_number_service_server::MemberNumberServiceServer;
use app_protobuf::membership::api::access_rule_service_server::AccessRuleServiceServer;
use app_protobuf::membership::api::group_service_server::GroupServiceServer;
use app_protobuf::membership::api::invitation_service_server::InvitationServiceServer;
use app_protobuf::membership::api::join_request_service_server::JoinRequestServiceServer;
use app_protobuf::membership::api::member_service_server::MemberServiceServer;
use app_protobuf::membership::api::role_service_server::RoleServiceServer;
use app_protobuf::membership::api::service_account_service_server::ServiceAccountServiceServer;
use app_protobuf::membership::api::site_settings_service_server::SiteSettingsServiceServer;
use app_protobuf::membership::edge::invitation_service_server::InvitationServiceServer as InvitationEdgeServiceServer;
use app_protobuf::notification::api::inbox_service_server::InboxServiceServer;
use app_protobuf::notification::api::mail_service_server::MailServiceServer;
use app_protobuf::notification::api::preference_service_server::PreferenceServiceServer;
use auth::rpc::api::{
    AuditRpc, ContactVerificationRpc, EnrolmentLinkRpc, PasskeyRpc, PasswordRpc,
    ServiceAccountSecretRpc, SessionRpc, SignInSettingsRpc, TotpRpc, UpstreamIdentityRpc,
    UpstreamProviderRpc,
};
use auth::rpc::edge::{
    EmailCodeSignInRpc, PasskeySignInRpc, PasswordSignInRpc, SignInRpc, TotpSignInRpc,
    UpstreamSignInRpc,
};
use auth::rpc::interceptor::AuthLayer;
use auth::services::audit::AuditService;
use auth::services::authenticate::Authenticator;
use auth::services::email_code::EmailCodeService;
use auth::services::passkey::PasskeyService;
use auth::services::password::PasswordService;
use auth::services::secret::ServiceAccountSecretService;
use auth::services::session::SessionService;
use auth::services::settings::SignInSettingsService;
use auth::services::sign_in::SignInService;
use auth::services::totp::TotpService;
use auth::services::upstream::UpstreamService;
use auth::services::upstream::provider::UpstreamProviderService;
use base::rpc::edge::{EdgeAuth, SiteRpc};
use base::services::config::ConfigLoader;
use connection::rpc::api::{
    ApplicationRpc, PortalRpc, SamlCertificateRpc, SigningKeyRpc, WebhookRpc,
};
use connection::rpc::edge::{AuthorizationEdgeRpc, ForwardAuthEdgeRpc, LogoutEdgeRpc};
use connection::services::application::ApplicationService;
use connection::services::authorization::AuthorizationService;
use connection::services::client_secret::ClientSecretService;
use connection::services::forward_auth::ForwardAuthService;
use connection::services::logout::LogoutService;
use connection::services::portal::PortalService;
use connection::services::saml_certificate::SamlCertificateService;
use connection::services::saml_sso::SamlSsoService;
use connection::services::signing_key::SigningKeyService;
use connection::services::webhook::WebhookService;
use example::rpc::api::MemberNumberRpc;
use example::services::member_number::MemberNumberService;
use membership::rpc::api::{
    AccessRuleRpc, GroupRpc, InvitationRpc, JoinRequestRpc, MemberRpc, RoleRpc, ServiceAccountRpc,
    SiteSettingsRpc,
};
use membership::rpc::edge::InvitationEdgeRpc;
use membership::services::access_rule::AccessRuleService;
use membership::services::group::GroupService;
use membership::services::invitation::InvitationService;
use membership::services::join_request::JoinRequestService;
use membership::services::member::MemberService;
use membership::services::resolver::PermissionResolver;
use membership::services::role::RoleService;
use membership::services::service_account::ServiceAccountService;
use membership::services::site::SiteSettingsService;
use notification::rpc::api::{InboxRpc, MailRpc, PreferenceRpc};
use notification::services::inbox::InboxService;
use notification::services::mail::MailAdminService;
use notification::services::preference::PreferenceService;
use std::net::SocketAddr;
use tokio_util::sync::CancellationToken;
use tonic::service::{InterceptorLayer, Routes};
use tonic::transport::Server;
use tonic::transport::server::{Router, TcpIncoming};
use tower::layer::util::{Identity, Stack};

/// The layers of the api listener: [`AuthLayer`], a credential required.
type ApiLayers = Stack<AuthLayer, Identity>;
/// The layers of the edge listener: [`EdgeAuth`] in front of every call,
/// then [`AuthLayer`] with an optional credential. The layer added first is
/// the outermost, so the secret is checked before any credential is looked
/// up.
type EdgeLayers = Stack<AuthLayer, Stack<InterceptorLayer<EdgeAuth>, Identity>>;

/// Bind both listeners; the future serves on them until `shutdown` is
/// cancelled, then the servers stop accepting and finish the requests in
/// flight. It ends early only when a server fails.
pub fn serve(
    services: &Services,
    settings: &Settings,
    health: &HealthCheck,
    shutdown: CancellationToken,
) -> anyhow::Result<impl Future<Output = anyhow::Result<()>> + Send + 'static> {
    let edge_secret = settings.edge_secret.as_deref().context(
        "EDGE_SECRET is not set: the edge listener needs the secret the web server presents",
    )?;
    let edge_auth = EdgeAuth::new(edge_secret).context("reading EDGE_SECRET")?;
    let api_incoming = bind(settings.grpc_api_listen, "GRPC_API_LISTEN")?;
    let edge_incoming = bind(settings.grpc_edge_listen, "GRPC_EDGE_LISTEN")?;
    let api = api_router(services, health);
    let edge = edge_router(services, health, edge_auth);

    tracing::info!(
        api = %settings.grpc_api_listen,
        edge = %settings.grpc_edge_listen,
        "gRPC worker listening"
    );
    let edge_shutdown = shutdown.clone();
    Ok(async move {
        tokio::try_join!(
            api.serve_with_incoming_shutdown(api_incoming, shutdown.cancelled_owned()),
            edge.serve_with_incoming_shutdown(edge_incoming, edge_shutdown.cancelled_owned()),
        )
        .map(|((), ())| ())
        .context("the gRPC server failed")
    })
}

fn bind(listen: SocketAddr, setting: &str) -> anyhow::Result<TcpIncoming> {
    TcpIncoming::bind(listen)
        .with_context(|| format!("binding the gRPC listener to {listen} ({setting})"))
}

/// The `api` services: callable by any authenticated caller, each call
/// guarded by the permission proof.
fn api_router(services: &Services, health: &HealthCheck) -> Router<ApiLayers> {
    let authenticator = services.provide::<Authenticator, _>().clone();
    let (_, register) = services
        .clone()
        .compose_grpc_service(|_| health.grpc_service())
        // membership
        .compose_grpc_service(|s| {
            MemberServiceServer::new(MemberRpc::new(
                s.provide::<MemberService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            ServiceAccountServiceServer::new(ServiceAccountRpc::new(
                s.provide::<ServiceAccountService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            GroupServiceServer::new(GroupRpc::new(
                s.provide::<GroupService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            RoleServiceServer::new(RoleRpc::new(
                s.provide::<RoleService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            InvitationServiceServer::new(InvitationRpc::new(
                s.provide::<InvitationService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            AccessRuleServiceServer::new(AccessRuleRpc::new(
                s.provide::<AccessRuleService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            JoinRequestServiceServer::new(JoinRequestRpc::new(
                s.provide::<JoinRequestService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            SiteSettingsServiceServer::new(SiteSettingsRpc::new(
                s.provide::<SiteSettingsService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        // auth
        .compose_grpc_service(|s| {
            SessionServiceServer::new(SessionRpc::new(
                s.provide::<SessionService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            ServiceAccountSecretServiceServer::new(ServiceAccountSecretRpc::new(
                s.provide::<ServiceAccountSecretService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            PasskeyServiceServer::new(PasskeyRpc::new(
                s.provide::<PasskeyService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            PasswordServiceServer::new(PasswordRpc::new(
                s.provide::<PasswordService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            TotpServiceServer::new(TotpRpc::new(
                s.provide::<TotpService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            ContactVerificationServiceServer::new(ContactVerificationRpc::new(
                s.provide::<EmailCodeService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            UpstreamIdentityServiceServer::new(UpstreamIdentityRpc::new(
                s.provide::<UpstreamService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            UpstreamProviderServiceServer::new(UpstreamProviderRpc::new(
                s.provide::<UpstreamProviderService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            AuditServiceServer::new(AuditRpc::new(
                s.provide::<AuditService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            EnrolmentLinkServiceServer::new(EnrolmentLinkRpc::new(
                s.provide::<SignInService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            SignInSettingsServiceServer::new(SignInSettingsRpc::new(
                s.provide::<SignInSettingsService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        // connection
        .compose_grpc_service(|s| {
            ApplicationServiceServer::new(ApplicationRpc::new(
                s.provide::<ApplicationService, _>().clone(),
                s.provide::<ClientSecretService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            SigningKeyServiceServer::new(SigningKeyRpc::new(
                s.provide::<SigningKeyService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            SamlCertificateServiceServer::new(SamlCertificateRpc::new(
                s.provide::<SamlCertificateService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            PortalServiceServer::new(PortalRpc::new(
                s.provide::<PortalService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            WebhookServiceServer::new(WebhookRpc::new(
                s.provide::<WebhookService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        // notification
        .compose_grpc_service(|s| {
            PreferenceServiceServer::new(PreferenceRpc::new(
                s.provide::<PreferenceService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            MailServiceServer::new(MailRpc::new(
                s.provide::<MailAdminService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            InboxServiceServer::new(InboxRpc::new(
                s.provide::<InboxService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        // example
        .compose_grpc_service(|s| {
            MemberNumberServiceServer::new(MemberNumberRpc::new(
                s.provide::<MemberNumberService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .into_router_fn();
    register(
        Server::builder()
            .layer(AuthLayer::required(authenticator))
            .add_routes(Routes::default()),
    )
}

/// The `edge` services: callable only by the web server. `auth` wraps the
/// whole router, so a call without the secret is `UNAUTHENTICATED` whatever
/// it asks for. Never register an `edge` service in [`api_router`].
fn edge_router(services: &Services, health: &HealthCheck, auth: EdgeAuth) -> Router<EdgeLayers> {
    let authenticator = services.provide::<Authenticator, _>().clone();
    let (_, register) = services
        .clone()
        .compose_grpc_service(|_| health.grpc_service())
        // base
        .compose_grpc_service(|s| {
            SiteServiceServer::new(SiteRpc::new(s.provide::<ConfigLoader, _>().clone()))
        })
        // membership
        .compose_grpc_service(|s| {
            InvitationEdgeServiceServer::new(InvitationEdgeRpc::new(
                s.provide::<InvitationService, _>().clone(),
            ))
        })
        // auth
        .compose_grpc_service(|s| {
            SignInServiceServer::new(SignInRpc::new(s.provide::<SignInService, _>().clone()))
        })
        .compose_grpc_service(|s| {
            PasskeySignInServiceServer::new(PasskeySignInRpc::new(
                s.provide::<PasskeyService, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            PasswordSignInServiceServer::new(PasswordSignInRpc::new(
                s.provide::<PasswordService, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            TotpSignInServiceServer::new(TotpSignInRpc::new(s.provide::<TotpService, _>().clone()))
        })
        .compose_grpc_service(|s| {
            EmailCodeSignInServiceServer::new(EmailCodeSignInRpc::new(
                s.provide::<EmailCodeService, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            UpstreamSignInServiceServer::new(UpstreamSignInRpc::new(
                s.provide::<UpstreamService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        // connection
        .compose_grpc_service(|s| {
            AuthorizationServiceServer::new(AuthorizationEdgeRpc::new(
                s.provide::<AuthorizationService, _>().clone(),
                s.provide::<SamlSsoService, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            ForwardAuthServiceServer::new(ForwardAuthEdgeRpc::new(
                s.provide::<ForwardAuthService, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            LogoutServiceServer::new(LogoutEdgeRpc::new(s.provide::<LogoutService, _>().clone()))
        })
        .into_router_fn();
    register(
        Server::builder()
            .layer(InterceptorLayer::new(auth))
            .layer(AuthLayer::optional(authenticator))
            .add_routes(Routes::default()),
    )
}
