//! The SAML IdP metadata endpoint.

use crate::services::saml::{RenderSamlMetadata, SAML_METADATA_PATH, SamlMetadataService};
use axum::Router;
use axum::extract::State;
use axum::http::{Method, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use kanau::processor::Processor;
use tower_http::cors::{Any, CorsLayer};

/// Serves the SAML IdP metadata, public like the OIDC documents.
#[derive(Clone)]
pub struct SamlHttp {
    metadata: SamlMetadataService,
}

impl SamlHttp {
    pub const fn new(metadata: SamlMetadataService) -> Self {
        Self { metadata }
    }

    /// The endpoint, for the `http` worker to serve.
    pub fn router(self) -> Router {
        Router::new()
            .route(SAML_METADATA_PATH, get(metadata))
            .layer(
                CorsLayer::new()
                    .allow_origin(Any)
                    .allow_methods([Method::GET]),
            )
            .with_state(self)
    }
}

async fn metadata(State(http): State<SamlHttp>) -> Response {
    match http.metadata.process(RenderSamlMetadata).await {
        Ok(xml) => (
            [
                (header::CONTENT_TYPE, "application/samlmetadata+xml"),
                (header::CACHE_CONTROL, "public, max-age=300"),
            ],
            xml,
        )
            .into_response(),
        Err(error) => super::internal_error(&error),
    }
}
