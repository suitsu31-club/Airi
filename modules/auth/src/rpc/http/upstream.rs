//! The upstream providers' callback, served by `app-server`'s `http`
//! worker:
//!
//! | Method | Path                 | Serves                                   |
//! |--------|----------------------|------------------------------------------|
//! | `GET`  | `/upstream/callback` | the redirection URI of every provider    |
//!
//! Register `@auth/upstream`'s `redirect_uri`, which a reverse proxy on
//! the web origin's host routes here, with each provider. Every request is
//! answered `303 See Other` to a page of the web origin, never cached,
//! without a `Referer` (the query held a code), and clears the browser
//! binding cookie, which works once.

use super::{CLEAR_UPSTREAM_BINDING, upstream_binding};
use crate::services::upstream::{FinishUpstream, UpstreamService};
use axum::Router;
use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use kanau::processor::Processor;

/// The upstream providers' callback.
#[derive(Clone)]
pub struct UpstreamHttp {
    upstream: UpstreamService,
}

impl UpstreamHttp {
    pub const fn new(upstream: UpstreamService) -> Self {
        Self { upstream }
    }

    /// Every endpoint, for the `http` worker to serve.
    pub fn router(self) -> Router {
        Router::new()
            .route("/upstream/callback", get(callback))
            .with_state(self)
    }
}

/// The callback's query: the first value of each parameter it reads.
fn query(raw: Option<&str>, binding: Option<&str>) -> FinishUpstream {
    let mut finish = FinishUpstream {
        binding: binding.map(str::to_owned),
        ..FinishUpstream::default()
    };
    for (name, value) in url::form_urlencoded::parse(raw.unwrap_or_default().as_bytes()) {
        let slot = match name.as_ref() {
            "state" => &mut finish.state,
            "code" => &mut finish.code,
            "error" => &mut finish.error,
            "iss" => &mut finish.iss,
            _ => continue,
        };
        if slot.is_none() {
            *slot = Some(value.into_owned());
        }
    }
    finish
}

async fn callback(
    State(http): State<UpstreamHttp>,
    RawQuery(raw): RawQuery,
    headers: HeaderMap,
) -> Response {
    let finish = FinishUpstream {
        user_agent: headers
            .get(header::USER_AGENT)
            .and_then(|agent| agent.to_str().ok())
            .map(str::to_owned),
        ..query(raw.as_deref(), upstream_binding(&headers))
    };
    let finished = http.upstream.process(finish).await;
    let mut response = match finished {
        Ok(location) => (StatusCode::SEE_OTHER, [(header::LOCATION, location)]).into_response(),
        Err(error) => {
            tracing::error!(%error, "the upstream callback failed");
            (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
        }
    };
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::SET_COOKIE,
        HeaderValue::from_static(CLEAR_UPSTREAM_BINDING),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_value_of_each_parameter_counts() {
        let finish = query(
            Some("state=ust_a&code=c1&code=c2&iss=https%3A%2F%2Fop.example&other=x"),
            Some("upb_b"),
        );
        assert_eq!(finish.state.as_deref(), Some("ust_a"));
        assert_eq!(finish.code.as_deref(), Some("c1"));
        assert_eq!(finish.iss.as_deref(), Some("https://op.example"));
        assert_eq!(finish.error, None);
        assert_eq!(finish.binding.as_deref(), Some("upb_b"));
    }
}
