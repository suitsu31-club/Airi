//! `/userinfo`: the claims about the member an access token was issued
//! for, as JSON (OpenID Connect Core §5.3), never cached. Errors are
//! bearer token challenges (RFC 6750 §3).

use super::token::{Body, authorization, no_store};
use super::{OidcHttp, internal_error};
use crate::services::token::{GetUserInfo, UserInfoError};
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Form, Json};
use kanau::processor::Processor;
use serde_json::json;

pub(super) async fn userinfo_get(State(http): State<OidcHttp>, headers: HeaderMap) -> Response {
    userinfo(&http, &headers, Vec::new()).await
}

/// A POST may carry the token in the header or, as `access_token`, in its
/// form body (RFC 6750 §2.2), not both.
pub(super) async fn userinfo_post(
    State(http): State<OidcHttp>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let params = body.map(|Form(params)| params).unwrap_or_default();
    userinfo(&http, &headers, params).await
}

async fn userinfo(http: &OidcHttp, headers: &HeaderMap, params: Vec<(String, String)>) -> Response {
    let answered = http
        .tokens
        .process(GetUserInfo {
            authorization: authorization(headers),
            params,
        })
        .await;
    no_store(match answered {
        Ok(claims) => Json(claims).into_response(),
        Err(error) => error_response(&error),
    })
}

/// The challenge of `error`: `401` (`400` for a malformed request, `403`
/// for a missing scope) with `WWW-Authenticate`, and the error as JSON
/// unless no token was sent; `500` for an internal failure.
fn error_response(error: &UserInfoError) -> Response {
    let status = match error {
        UserInfoError::Internal(error) => return internal_error(error),
        UserInfoError::MissingToken | UserInfoError::InvalidToken => StatusCode::UNAUTHORIZED,
        UserInfoError::InvalidRequest(_) => StatusCode::BAD_REQUEST,
        UserInfoError::InsufficientScope => StatusCode::FORBIDDEN,
    };
    let Some(code) = error.code() else {
        return (
            status,
            [(header::WWW_AUTHENTICATE, r#"Bearer realm="userinfo""#)],
        )
            .into_response();
    };
    let mut challenge = format!(
        r#"Bearer realm="userinfo", error="{code}", error_description="{}""#,
        error.description()
    );
    if let UserInfoError::InsufficientScope = error {
        challenge.push_str(r#", scope="openid""#);
    }
    let mut response = (
        status,
        Json(json!({
            "error": code,
            "error_description": error.description(),
        })),
    )
        .into_response();
    if let Ok(challenge) = HeaderValue::try_from(challenge) {
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, challenge);
    }
    response
}
