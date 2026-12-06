//! The HTTP worker: serves the public HTTP endpoints of the modules' `rpc`
//! layers (those an external specification defines, such as OIDC's) on
//! `HTTP_LISTEN`. Each module's router is merged into [`router`].

use super::Services;
use crate::settings::Settings;
use anyhow::Context;
use auth::rpc::http::UpstreamHttp;
use auth::services::upstream::UpstreamService;
use connection::rpc::http::{ForwardAuthHttp, OidcHttp, SamlHttp};
use connection::services::authorization::AuthorizationService;
use connection::services::forward_auth::ForwardAuthService;
use connection::services::logout::LogoutService;
use connection::services::oidc_metadata::OidcMetadataService;
use connection::services::saml::SamlMetadataService;
use connection::services::saml_slo::SamlLogoutService;
use connection::services::saml_sso::SamlSsoService;
use connection::services::token::TokenService;
use tokio_util::sync::CancellationToken;

/// Bind the listener; the future serves on it until `shutdown` is
/// cancelled, then stops accepting and finishes the requests in flight. It
/// ends early only when the server fails.
pub async fn serve(
    services: &Services,
    settings: &Settings,
    shutdown: CancellationToken,
) -> anyhow::Result<impl Future<Output = anyhow::Result<()>> + Send + 'static> {
    let addr = settings.http_listen;
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .with_context(|| format!("binding the HTTP listener to {addr} (HTTP_LISTEN)"))?;
    let router = router(services);
    tracing::info!(http = %addr, "HTTP worker listening");
    Ok(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(shutdown.cancelled_owned())
            .await
            .context("the HTTP server failed")
    })
}

/// Every module's public endpoints. Paths nobody serves are `404`.
fn router(services: &Services) -> axum::Router {
    OidcHttp::new(
        services.provide::<OidcMetadataService, _>().clone(),
        services.provide::<AuthorizationService, _>().clone(),
        services.provide::<TokenService, _>().clone(),
        services.provide::<LogoutService, _>().clone(),
    )
    .router()
    .merge(UpstreamHttp::new(services.provide::<UpstreamService, _>().clone()).router())
    .merge(ForwardAuthHttp::new(services.provide::<ForwardAuthService, _>().clone()).router())
    .merge(
        SamlHttp::new(
            services.provide::<SamlMetadataService, _>().clone(),
            services.provide::<SamlSsoService, _>().clone(),
            services.provide::<SamlLogoutService, _>().clone(),
        )
        .router(),
    )
}
