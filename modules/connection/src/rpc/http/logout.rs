//! `/end_session`: RP-initiated logout (OpenID Connect RP-Initiated Logout
//! 1.0). Every request is answered with `303 See Other` to where the
//! browser goes next, never cached.

use super::{OidcHttp, internal_error};
use crate::services::logout::BeginLogout;
use axum::Form;
use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use kanau::processor::Processor;

pub(super) async fn end_session_get(
    State(http): State<OidcHttp>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let params = url::form_urlencoded::parse(query.unwrap_or_default().as_bytes())
        .into_owned()
        .collect();
    end_session(&http, params, &headers).await
}

pub(super) async fn end_session_post(
    State(http): State<OidcHttp>,
    headers: HeaderMap,
    Form(params): Form<Vec<(String, String)>>,
) -> Response {
    end_session(&http, params, &headers).await
}

/// Begin the logout request `params` with the browser's session cookie,
/// and send the browser where it goes next.
async fn end_session(
    http: &OidcHttp,
    params: Vec<(String, String)>,
    headers: &HeaderMap,
) -> Response {
    let begun = http
        .logout
        .process(BeginLogout {
            params,
            session_token: auth::rpc::http::session_token(headers).map(str::to_owned),
        })
        .await;
    let mut response = match begun {
        Ok(location) => (StatusCode::SEE_OTHER, [(header::LOCATION, location)]).into_response(),
        Err(error) => internal_error(&error),
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}
