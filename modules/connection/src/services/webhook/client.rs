//! [`WebhookClient`]: posts signed deliveries to webhook endpoints.

use crate::utils::webhook::{check_target, is_public, signature};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::CONTENT_TYPE;
use std::error::Error as StdError;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use url::Url;

/// How long a delivery may take, connecting included.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// How long connecting may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// Posts deliveries. Follows no redirect, uses no proxy, and never reads a
/// response body.
#[derive(Clone)]
pub struct WebhookClient {
    /// Connects only to public addresses.
    strict: reqwest::Client,
    /// Connects anywhere, for `allow_private_targets`.
    permissive: reqwest::Client,
}

/// How one attempt went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempt {
    /// `None` when no answer came.
    pub response_status: Option<u16>,
    pub duration: Duration,
    /// Why it failed; `None` exactly for a `2xx` answer.
    pub error: Option<String>,
}

impl Attempt {
    /// An attempt refused before any request was made.
    fn refused(error: String) -> Self {
        Self {
            response_status: None,
            duration: Duration::ZERO,
            error: Some(error),
        }
    }
}

/// Resolves names to their public addresses only, so a public name can't
/// lead a delivery into the private network.
struct PublicOnlyResolver;

impl Resolve for PublicOnlyResolver {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let public: Vec<_> = found.filter(|addr| is_public(addr.ip())).collect();
            if public.is_empty() {
                return Err("the target resolves to no public address".into());
            }
            let addrs: Addrs = Box::new(public.into_iter());
            Ok(addrs)
        })
    }
}

fn builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(REQUEST_TIMEOUT)
        .connect_timeout(CONNECT_TIMEOUT)
        .user_agent(concat!("Airi/", env!("CARGO_PKG_VERSION")))
}

impl WebhookClient {
    pub fn new() -> reqwest::Result<Self> {
        Ok(Self {
            strict: builder()
                .dns_resolver(Arc::new(PublicOnlyResolver))
                .build()?,
            permissive: builder().build()?,
        })
    }

    /// Post `body` to `url` as message `msg_id`, signed with `key` under the
    /// Standard Webhooks scheme. `allow_private` lets it reach non-public
    /// addresses and plain `http`.
    pub async fn send(
        &self,
        url: &str,
        allow_private: bool,
        msg_id: &str,
        body: String,
        key: &[u8],
    ) -> Attempt {
        let url = match Url::parse(url) {
            Ok(url) => url,
            Err(error) => return Attempt::refused(format!("the URL is invalid: {error}")),
        };
        if let Err(refused) = check_target(&url, allow_private) {
            return Attempt::refused(refused.to_string());
        }
        let timestamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |since| {
                i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
            });
        let signed = signature(key, msg_id, timestamp, &body);
        let client = if allow_private {
            &self.permissive
        } else {
            &self.strict
        };
        let started = Instant::now();
        let sent = client
            .post(url)
            .header(CONTENT_TYPE, "application/json")
            .header("webhook-id", msg_id)
            .header("webhook-timestamp", timestamp)
            .header("webhook-signature", signed)
            .body(body)
            .send()
            .await;
        let duration = started.elapsed();
        match sent {
            Ok(response) => {
                let status = response.status();
                Attempt {
                    response_status: Some(status.as_u16()),
                    duration,
                    error: (!status.is_success())
                        .then(|| format!("the endpoint answered {status}")),
                }
            }
            Err(error) => Attempt {
                response_status: None,
                duration,
                error: Some(describe(&error.without_url())),
            },
        }
    }
}

/// `error` and its causes, which reqwest's message leaves out (e.g. why a
/// name did not resolve).
fn describe(error: &reqwest::Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(next) = cause {
        let message = next.to_string();
        if !text.ends_with(&message) {
            text.push_str(": ");
            text.push_str(&message);
        }
        cause = next.source();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn public_only_resolver_refuses_localhost() {
        let name: Name = "localhost".parse().unwrap();
        let error = PublicOnlyResolver.resolve(name).await.err().unwrap();
        assert_eq!(
            error.to_string(),
            "the target resolves to no public address"
        );
    }
}
