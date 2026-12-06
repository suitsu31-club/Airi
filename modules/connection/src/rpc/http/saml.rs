//! The SAML endpoints: the IdP metadata, single sign-on, single logout,
//! and the hand-over of a message that waited for the member.
//!
//! `/saml/sso` and `/saml/slo` take a request over HTTP-Redirect (`GET`,
//! its raw query) or HTTP-POST (a form). They, and `/saml/deliver`, answer
//! either with `303 See Other` (to a page of the web frontend, or to the
//! service provider with an HTTP-Redirect message) or with a page that
//! posts the message to the service provider ([`post_page`]). Nothing they
//! answer is cached.

use crate::entities::redis::saml::{SamlDelivery, SamlInput};
use crate::services::saml::{
    RenderSamlMetadata, SAML_METADATA_PATH, SAML_SLO_PATH, SAML_SSO_PATH, SamlMetadataService,
};
use crate::services::saml_message::SAML_DELIVER_PATH;
use crate::services::saml_slo::{BeginSamlLogout, SamlLogoutService};
use crate::services::saml_sso::{BeginSso, SamlSsoService, SamlStep, TakeDelivery};
use aws_lc_rs::digest::{SHA256, digest};
use axum::extract::{Query, RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Form, Router};
use base::Error;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use kanau::processor::Processor;
use serde::Deserialize;
use std::sync::LazyLock;
use tower_http::cors::{Any, CorsLayer};

/// Serves the SAML endpoints.
#[derive(Clone)]
pub struct SamlHttp {
    metadata: SamlMetadataService,
    sso: SamlSsoService,
    logout: SamlLogoutService,
}

impl SamlHttp {
    pub const fn new(
        metadata: SamlMetadataService,
        sso: SamlSsoService,
        logout: SamlLogoutService,
    ) -> Self {
        Self {
            metadata,
            sso,
            logout,
        }
    }

    /// Every endpoint, for the `http` worker to serve.
    pub fn router(self) -> Router {
        // Public like the OIDC documents: any origin may read it.
        let documents = Router::new()
            .route(SAML_METADATA_PATH, get(metadata))
            .layer(
                CorsLayer::new()
                    .allow_origin(Any)
                    .allow_methods([Method::GET]),
            );
        Router::new()
            .merge(documents)
            // Without CORS.
            .route(SAML_SSO_PATH, get(sso_redirect).post(sso_post))
            .route(SAML_SLO_PATH, get(slo_redirect).post(slo_post))
            .route(SAML_DELIVER_PATH, get(deliver))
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

/// The script of [`post_page`]: the only one its policy allows.
const SUBMIT_SCRIPT: &str = "document.forms[0].submit()";

/// The policy of [`post_page`]: nothing loads, and only [`SUBMIT_SCRIPT`]
/// runs. No `form-action`: browsers apply it to the redirects that follow
/// the post, which belong to the service provider.
static POST_PAGE_POLICY: LazyLock<HeaderValue> = LazyLock::new(|| {
    let hash = STANDARD.encode(digest(&SHA256, SUBMIT_SCRIPT.as_bytes()));
    let policy = format!(
        "default-src 'none'; script-src 'sha256-{hash}'; base-uri 'none'; frame-ancestors 'none'"
    );
    // Base64 and the text around it are visible ASCII, so this never fails.
    HeaderValue::from_str(&policy)
        .unwrap_or_else(|_| HeaderValue::from_static("default-src 'none'"))
});

/// `text` as HTML text or a quoted attribute value.
fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// A page that posts `fields` to `action` as soon as it loads, with a
/// button for browsers without scripts. saml-rs's own form submits from an
/// inline `onload`, which a content security policy can't allow by hash.
fn post_page(action: &str, fields: &[(String, String)]) -> String {
    let mut page = format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><title>Continue</title></head><body><form method="post" action="{}">"#,
        escape(action)
    );
    for (name, value) in fields {
        page.push_str(&format!(
            r#"<input type="hidden" name="{}" value="{}">"#,
            escape(name),
            escape(value)
        ));
    }
    page.push_str(r#"<noscript><button type="submit">Continue</button></noscript></form><script>"#);
    page.push_str(SUBMIT_SCRIPT);
    page.push_str("</script></body></html>");
    page
}

/// The answer to the browser for `step`, never cached; `500` for an error.
fn respond(step: Result<SamlStep, Error>) -> Response {
    let mut response = match step {
        Ok(
            SamlStep::Redirect(location) | SamlStep::Deliver(SamlDelivery::Redirect { location }),
        ) => (StatusCode::SEE_OTHER, [(header::LOCATION, location)]).into_response(),
        Ok(SamlStep::Deliver(SamlDelivery::Post { action, fields })) => (
            [
                (
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("text/html; charset=utf-8"),
                ),
                (header::CONTENT_SECURITY_POLICY, POST_PAGE_POLICY.clone()),
            ],
            post_page(&action, &fields),
        )
            .into_response(),
        Err(error) => super::internal_error(&error),
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// The session token of the browser's session cookie, if any.
fn session_token(headers: &HeaderMap) -> Option<String> {
    auth::rpc::http::session_token(headers).map(str::to_owned)
}

async fn sso(http: &SamlHttp, input: SamlInput, headers: &HeaderMap) -> Response {
    respond(
        http.sso
            .process(BeginSso {
                input,
                session_token: session_token(headers),
            })
            .await,
    )
}

async fn sso_redirect(
    State(http): State<SamlHttp>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let query = query.unwrap_or_default();
    sso(&http, SamlInput::Redirect { query }, &headers).await
}

async fn sso_post(
    State(http): State<SamlHttp>,
    headers: HeaderMap,
    Form(fields): Form<Vec<(String, String)>>,
) -> Response {
    sso(&http, SamlInput::Post { fields }, &headers).await
}

async fn slo(http: &SamlHttp, input: SamlInput, headers: &HeaderMap) -> Response {
    respond(
        http.logout
            .process(BeginSamlLogout {
                input,
                session_token: session_token(headers),
            })
            .await,
    )
}

async fn slo_redirect(
    State(http): State<SamlHttp>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let query = query.unwrap_or_default();
    slo(&http, SamlInput::Redirect { query }, &headers).await
}

async fn slo_post(
    State(http): State<SamlHttp>,
    headers: HeaderMap,
    Form(fields): Form<Vec<(String, String)>>,
) -> Response {
    slo(&http, SamlInput::Post { fields }, &headers).await
}

#[derive(Deserialize)]
struct DeliverParams {
    #[serde(default)]
    id: String,
}

async fn deliver(State(http): State<SamlHttp>, Query(params): Query<DeliverParams>) -> Response {
    respond(http.sso.process(TakeDelivery { id: params.id }).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_post_page_escapes_what_it_is_given() {
        let page = post_page(
            "https://sp.example.com/acs?a=1&b=2",
            &[
                ("SAMLResponse".to_owned(), "PHNhbWw+".to_owned()),
                (
                    "RelayState".to_owned(),
                    r#""><script>alert(1)</script>"#.to_owned(),
                ),
            ],
        );
        assert_eq!(page.matches("<script>").count(), 1);
        assert!(page.contains(&format!("<script>{SUBMIT_SCRIPT}</script>")));
        assert!(page.contains(r#"action="https://sp.example.com/acs?a=1&amp;b=2""#));
        assert!(page.contains(
            r#"name="RelayState" value="&quot;&gt;&lt;script&gt;alert(1)&lt;/script&gt;""#
        ));
        assert!(page.contains(r#"name="SAMLResponse" value="PHNhbWw+""#));
    }

    #[test]
    fn the_policy_allows_the_script_by_its_hash() {
        let policy = POST_PAGE_POLICY.to_str().unwrap();
        assert!(policy.starts_with("default-src 'none'; script-src 'sha256-"));
        assert!(policy.ends_with("; base-uri 'none'; frame-ancestors 'none'"));
    }
}
