//! The public HTTP endpoints of OIDC and SAML, served by `app-server`'s
//! `http` worker:
//!
//! | Method       | Path                                | Serves                       |
//! |--------------|-------------------------------------|------------------------------|
//! | `GET`        | `/.well-known/openid-configuration` | the discovery document       |
//! | `GET`        | `/jwks`                             | the JWKS document            |
//! | `GET`/`POST` | `/authorize`                        | the authorization endpoint   |
//! | `POST`       | `/token`                            | the token endpoint           |
//! | `POST`       | `/revoke`                           | the revocation endpoint      |
//! | `POST`       | `/introspect`                       | the introspection endpoint   |
//! | `GET`/`POST` | `/userinfo`                         | the userinfo endpoint        |
//! | `GET`/`POST` | `/end_session`                      | the end-session endpoint     |
//! | `GET`        | `/saml/metadata`                    | the SAML IdP metadata        |
//! | `GET`/`POST` | `/saml/sso`                         | SAML single sign-on          |
//! | `GET`/`POST` | `/saml/slo`                         | SAML single logout           |
//! | `GET`        | `/saml/deliver`                     | a waiting SAML message       |
//!
//! Paths are relative to the listener root. The issuer may carry a path
//! (`https://id.example.com/oidc`): the reverse proxy in front of the
//! listener then strips it, and the documents list the URLs under the
//! issuer. The documents are public, so any origin may read them (CORS),
//! and caches may keep them for 5 minutes. `/authorize` and `/end_session`
//! answer every request with `303 See Other` to where the browser goes
//! next, never cached. `/token` and `/revoke` take form posts from any
//! origin (CORS), for public clients running in a browser; `/userinfo`
//! takes bearer tokens from any origin likewise, exposing its
//! `WWW-Authenticate` challenge; `/introspect` is for resource servers,
//! server to server. Their answers are never cached.
//!
//! [`ForwardAuthHttp`] serves the forward-auth endpoints for reverse
//! proxies on the same listener, and [`SamlHttp`] the SAML endpoints: the
//! IdP metadata, a public document like the OIDC ones, and the endpoints
//! browsers carry SAML messages to and from.

mod forward_auth;
mod logout;
mod saml;
mod token;
mod userinfo;

pub use forward_auth::{ForwardAuthHttp, GRANT_COOKIE, STATE_COOKIE};
pub use saml::SamlHttp;

use crate::services::authorization::{AuthorizationService, BeginAuthorization};
use crate::services::logout::LogoutService;
use crate::services::oidc_metadata::{
    AUTHORIZE_PATH, DISCOVERY_PATH, END_SESSION_PATH, INTROSPECT_PATH, JWKS_PATH,
    OidcMetadataService, REVOKE_PATH, RenderDiscovery, RenderJwks, TOKEN_PATH, USERINFO_PATH,
};
use crate::services::token::TokenService;
use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Form, Router};
use base::Error;
use kanau::processor::Processor;
use tower_http::cors::{Any, CorsLayer};

/// The OIDC endpoints.
#[derive(Clone)]
pub struct OidcHttp {
    metadata: OidcMetadataService,
    authorization: AuthorizationService,
    tokens: TokenService,
    logout: LogoutService,
}

impl OidcHttp {
    pub const fn new(
        metadata: OidcMetadataService,
        authorization: AuthorizationService,
        tokens: TokenService,
        logout: LogoutService,
    ) -> Self {
        Self {
            metadata,
            authorization,
            tokens,
            logout,
        }
    }

    /// Every endpoint, for the `http` worker to serve.
    pub fn router(self) -> Router {
        let documents = Router::new()
            .route(DISCOVERY_PATH, get(discovery))
            .route(JWKS_PATH, get(jwks))
            .layer(
                CorsLayer::new()
                    .allow_origin(Any)
                    .allow_methods([Method::GET]),
            );
        let tokens = Router::new()
            .route(TOKEN_PATH, post(token::token))
            .route(REVOKE_PATH, post(token::revoke))
            .layer(
                CorsLayer::new()
                    .allow_origin(Any)
                    .allow_methods([Method::POST])
                    .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE]),
            );
        let userinfo = Router::new()
            .route(
                USERINFO_PATH,
                get(userinfo::userinfo_get).post(userinfo::userinfo_post),
            )
            .layer(
                CorsLayer::new()
                    .allow_origin(Any)
                    .allow_methods([Method::GET, Method::POST])
                    .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE])
                    .expose_headers([header::WWW_AUTHENTICATE]),
            );
        Router::new()
            .merge(documents)
            .merge(tokens)
            .merge(userinfo)
            // Without CORS.
            .route(AUTHORIZE_PATH, get(authorize_get).post(authorize_post))
            .route(
                END_SESSION_PATH,
                get(logout::end_session_get).post(logout::end_session_post),
            )
            .route(INTROSPECT_PATH, post(token::introspect))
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
