//! `/token`, `/revoke` and `/introspect`: form posts answered with JSON
//! (RFC 6749 §5, RFC 7009 §2.2, RFC 7662 §2.2), never cached.

use super::{OidcHttp, internal_error};
use crate::services::token::{
    ExchangeToken, IntrospectToken, Introspection, IssuedTokens, RevokeToken, TokenError,
};
use axum::extract::State;
use axum::extract::rejection::FormRejection;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Form, Json};
use kanau::processor::Processor;
use serde_json::{Map, Value, json};

/// The form body of a request.
pub(super) type Body = Result<Form<Vec<(String, String)>>, FormRejection>;

pub(super) async fn token(
    State(http): State<OidcHttp>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let exchanged = match params(body) {
        Ok(params) => {
            http.tokens
                .process(ExchangeToken {
                    params,
                    authorization: authorization(&headers),
                })
                .await
        }
        Err(error) => Err(error),
    };
    no_store(match exchanged {
        Ok(issued) => Json(issued_body(issued)).into_response(),
        Err(error) => error_response(&error),
    })
}

pub(super) async fn revoke(
    State(http): State<OidcHttp>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let revoked = match params(body) {
        Ok(params) => {
            http.tokens
                .process(RevokeToken {
                    params,
                    authorization: authorization(&headers),
                })
                .await
        }
        Err(error) => Err(error),
    };
    no_store(match revoked {
        Ok(()) => StatusCode::OK.into_response(),
        Err(error) => error_response(&error),
    })
}

pub(super) async fn introspect(
    State(http): State<OidcHttp>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let introspected = match params(body) {
        Ok(params) => {
            http.tokens
                .process(IntrospectToken {
                    params,
                    authorization: authorization(&headers),
                })
                .await
        }
        Err(error) => Err(error),
    };
    no_store(match introspected {
        Ok(introspection) => Json(introspection_body(introspection)).into_response(),
        Err(error) => error_response(&error),
    })
}

/// The form parameters; `invalid_request` for any other body.
fn params(body: Body) -> Result<Vec<(String, String)>, TokenError> {
    body.map(|Form(params)| params).map_err(|_| {
        TokenError::InvalidRequest("the body must be application/x-www-form-urlencoded")
    })
}

/// The `Authorization` header; a value that isn't visible ASCII counts as
/// empty, which fails authentication.
pub(super) fn authorization(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::AUTHORIZATION)
        .map(|value| value.to_str().unwrap_or_default().to_owned())
}

/// `scope` as the responses carry it: space-separated, absent when empty.
fn insert_scope(body: &mut Map<String, Value>, scopes: &[String]) {
    if !scopes.is_empty() {
        body.insert("scope".to_owned(), Value::String(scopes.join(" ")));
    }
}

fn issued_body(issued: IssuedTokens) -> Value {
    let mut body = Map::new();
    body.insert("access_token".to_owned(), issued.access_token.into());
    body.insert("token_type".to_owned(), "Bearer".into());
    body.insert("expires_in".to_owned(), issued.expires_in.into());
    insert_scope(&mut body, &issued.scopes);
    if let Some(refresh_token) = issued.refresh_token {
        body.insert("refresh_token".to_owned(), refresh_token.into());
    }
    if let Some(id_token) = issued.id_token {
        body.insert("id_token".to_owned(), id_token.into());
    }
    Value::Object(body)
}

fn introspection_body(introspection: Introspection) -> Value {
    let Introspection::Active(token) = introspection else {
        return json!({ "active": false });
    };
    let mut body = Map::new();
    body.insert("active".to_owned(), true.into());
    insert_scope(&mut body, &token.scopes);
    body.insert("client_id".to_owned(), token.client_id.to_string().into());
    body.insert("sub".to_owned(), token.subject.to_string().into());
    body.insert("aud".to_owned(), token.audience.0.to_string().into());
    body.insert("iss".to_owned(), token.issuer.into());
    body.insert("exp".to_owned(), token.expires_at.into());
    body.insert("iat".to_owned(), token.issued_at.into());
    body.insert("token_type".to_owned(), "Bearer".into());
    Value::Object(body)
}

/// `400` with the error (`401` for failed client authentication,
/// challenging a `Basic` attempt); `500` for an internal failure.
fn error_response(error: &TokenError) -> Response {
    let status = match error {
        TokenError::Internal(error) => return internal_error(error),
        TokenError::InvalidClient { .. } => StatusCode::UNAUTHORIZED,
        _ => StatusCode::BAD_REQUEST,
    };
    let mut response = (
        status,
        Json(json!({
            "error": error.code(),
            "error_description": error.description(),
        })),
    )
        .into_response();
    if let TokenError::InvalidClient { basic: true } = error {
        response.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static(r#"Basic realm="token""#),
        );
    }
    response
}

/// `response`, marked never to be cached (RFC 6749 §5.1).
pub(super) fn no_store(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    response
}
