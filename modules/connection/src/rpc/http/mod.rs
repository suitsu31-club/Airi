//! The public HTTP endpoints of OIDC, served by `app-server`'s `http`
//! worker:
//!
//! | Method       | Path                                | Serves                     |
//! |--------------|-------------------------------------|----------------------------|
//! | `GET`        | `/.well-known/openid-configuration` | the discovery document     |
//! | `GET`        | `/jwks`                             | the JWKS document          |
//! | `GET`/`POST` | `/authorize`                        | the authorization endpoint |
//!
//! Paths are relative to the listener root. The issuer may carry a path
//! (`https://id.example.com/oidc`): the reverse proxy in front of the
//! listener then strips it, and the documents list the URLs under the
//! issuer. The documents are public, so any origin may read them (CORS),
//! and caches may keep them for 5 minutes. `/authorize` answers every
//! request with `303 See Other` to where the browser goes next, never
//! cached.

use crate::services::authorization::{AuthorizationService, BeginAuthorization};
use crate::services::oidc_metadata::{
    AUTHORIZE_PATH, DISCOVERY_PATH, JWKS_PATH, OidcMetadataService, RenderDiscovery, RenderJwks,
};
use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Form, Router};
use base::Error;
use kanau::processor::Processor;
use tower_http::cors::{Any, CorsLayer};

/// The OIDC endpoints.
#[derive(Clone)]
pub struct OidcHttp {
    metadata: OidcMetadataService,
    authorization: AuthorizationService,
}

impl OidcHttp {
    pub const fn new(metadata: OidcMetadataService, authorization: AuthorizationService) -> Self {
        Self {
            metadata,
            authorization,
        }
    }

    /// Every endpoint, for the `http` worker to serve.
    pub fn router(self) -> Router {
        let public = CorsLayer::new()
            .allow_origin(Any)
            .allow_methods([Method::GET]);
        Router::new()
            .route(DISCOVERY_PATH, get(discovery))
            .route(JWKS_PATH, get(jwks))
            .layer(public)
            // Added after the CORS layer: it does not apply here.
            .route(AUTHORIZE_PATH, get(authorize_get).post(authorize_post))
            .with_state(self)
    }
}

async fn discovery(State(http): State<OidcHttp>) -> Response {
    document(http.metadata.process(RenderDiscovery).await)
}

async fn jwks(State(http): State<OidcHttp>) -> Response {
    document(http.metadata.process(RenderJwks).await)
}

/// A rendered document, or `500` when it could not be rendered.
fn document(rendered: Result<String, Error>) -> Response {
    match rendered {
        Ok(json) => (
            [
                (header::CONTENT_TYPE, "application/json"),
                (header::CACHE_CONTROL, "public, max-age=300"),
            ],
            json,
        )
            .into_response(),
        Err(error) => internal_error(&error),
    }
}

async fn authorize_get(
    State(http): State<OidcHttp>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let params = url::form_urlencoded::parse(query.unwrap_or_default().as_bytes())
        .into_owned()
        .collect();
    authorize(&http, params, &headers).await
}

async fn authorize_post(
    State(http): State<OidcHttp>,
    headers: HeaderMap,
    Form(params): Form<Vec<(String, String)>>,
) -> Response {
    authorize(&http, params, &headers).await
}

/// Begin the authorization request `params` with the browser's session
/// cookie, and send the browser where it goes next.
async fn authorize(
    http: &OidcHttp,
    params: Vec<(String, String)>,
    headers: &HeaderMap,
) -> Response {
    let begun = http
        .authorization
        .process(BeginAuthorization {
            params,
            session_token: auth::rpc::http::session_token(headers).map(str::to_owned),
        })
        .await;
    let mut response = match begun {
        Ok(next) => (StatusCode::SEE_OTHER, [(header::LOCATION, next.location)]).into_response(),
        Err(error) => internal_error(&error),
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// `500`, logging `error`.
fn internal_error(error: &Error) -> Response {
    tracing::error!(%error, "an OIDC endpoint failed");
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}
