//! The public HTTP endpoints of OIDC, served by `app-server`'s `http`
//! worker:
//!
//! | Method | Path                                | Serves                      |
//! |--------|-------------------------------------|-----------------------------|
//! | `GET`  | `/.well-known/openid-configuration` | the discovery document      |
//! | `GET`  | `/jwks`                             | the JWKS document           |
//!
//! Paths are relative to the listener root. The issuer may carry a path
//! (`https://id.example.com/oidc`): the reverse proxy in front of the
//! listener then strips it, and the documents list the URLs under the
//! issuer. The documents are public, so any origin may read them (CORS),
//! and caches may keep them for 5 minutes.

use crate::services::oidc_metadata::{OidcMetadataService, RenderDiscovery, RenderJwks};
use axum::Router;
use axum::extract::State;
use axum::http::{Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use base::Error;
use kanau::processor::Processor;
use tower_http::cors::{Any, CorsLayer};

/// The OIDC endpoints.
#[derive(Clone)]
pub struct OidcHttp {
    metadata: OidcMetadataService,
}

impl OidcHttp {
    pub const fn new(metadata: OidcMetadataService) -> Self {
        Self { metadata }
    }

    /// Every endpoint, for the `http` worker to serve.
    pub fn router(self) -> Router {
        let public = CorsLayer::new()
            .allow_origin(Any)
            .allow_methods([Method::GET]);
        Router::new()
            .route("/.well-known/openid-configuration", get(discovery))
            .route("/jwks", get(jwks))
            .layer(public)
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

/// `500`, logging `error`.
fn internal_error(error: &Error) -> Response {
    tracing::error!(%error, "an OIDC endpoint failed");
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}
