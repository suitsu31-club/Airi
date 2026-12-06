//! `BackChannelLogoutService`: OpenID Connect Back-Channel Logout 1.0.
//!
//! When an `auth` session ends, every application that redeemed a code
//! bound to it (`connection.session_application`) and registered a
//! `backchannel_logout_uri` is posted a logout token naming the session
//! (`sid`) and the member (`sub`). A row is deleted once its token was
//! delivered or refused; a failed delivery (a network error or a `5xx`)
//! keeps its row and fails the whole run, so the event is retried and only
//! the failed deliveries are sent again.

use crate::config::ApplicationConnectionConfig;
use crate::entities::db::application::ApplicationId;
use crate::entities::db::session_application::{DeleteSessionApplication, SessionLogoutTargets};
use crate::services::now_utc;
use crate::services::signing_key::{ActiveSigningKey, SigningKeyService};
use crate::services::token::claims::unix_secs;
use crate::utils::jwt::{LOGOUT_TOKEN_TYPE, sign_rs256};
use anyhow::anyhow;
use base::Error;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use reqwest::header::CONTENT_TYPE;
use serde_json::{Value, json};
use std::time::Duration;
use url::form_urlencoded::Serializer;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};

/// How long a delivery may take.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a logout token is valid, in seconds.
const LOGOUT_TOKEN_LIFETIME_SECS: i64 = 120;
/// The `events` member that makes a JWT a logout token.
const BACKCHANNEL_LOGOUT_EVENT: &str = "http://schemas.openid.net/event/backchannel-logout";

/// Posts logout tokens to relying parties.
#[derive(Clone)]
pub struct BackChannelClient {
    http: reqwest::Client,
}

/// How posting a logout token went.
#[derive(Debug)]
enum Delivery {
    /// A `2xx` answer.
    Delivered,
    /// A `4xx` (or other non-`5xx`) answer: sending it again won't help.
    Refused(u16),
    /// A network error or a `5xx` answer: worth retrying.
    Failed(String),
}

impl BackChannelClient {
    /// A client that follows no redirect and gives every request 10 s.
    pub fn new() -> reqwest::Result<Self> {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(REQUEST_TIMEOUT)
            .user_agent(concat!("Airi/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self { http })
    }

    /// Post `logout_token` to `uri` as a form.
    async fn deliver(&self, uri: &str, logout_token: &str) -> Delivery {
        let body = Serializer::new(String::new())
            .append_pair("logout_token", logout_token)
            .finish();
        let sent = self
            .http
            .post(uri)
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .await;
        match sent {
            Ok(response) if response.status().is_success() => Delivery::Delivered,
            Ok(response) if response.status().is_server_error() => {
                Delivery::Failed(format!("the server answered {}", response.status()))
            }
            Ok(response) => Delivery::Refused(response.status().as_u16()),
            Err(error) => Delivery::Failed(error.to_string()),
        }
    }
}

/// The claims of the logout token `issuer` sends `application` when
/// `member`'s session `session` ends, issued at `now` (Unix seconds).
pub fn logout_token_claims(
    issuer: &str,
    member: Uuid,
    application: ApplicationId,
    session: Uuid,
    now: i64,
    jti: Uuid,
) -> Value {
    json!({
        "iss": issuer,
        "sub": member.to_string(),
        "aud": application.0.to_string(),
        "iat": now,
        "exp": now.saturating_add(LOGOUT_TOKEN_LIFETIME_SECS),
        "jti": jti.to_string(),
        "sid": session.to_string(),
        "events": { BACKCHANNEL_LOGOUT_EVENT: {} },
    })
}

/// Sends the logout tokens of ended sessions.
#[derive(Clone)]
pub struct BackChannelLogoutService {
    db: Db<PgSource, ReadWrite>,
    config: ConfigLoader,
    keys: SigningKeyService,
    client: BackChannelClient,
}

impl BackChannelLogoutService {
    pub const fn new(
        db: Db<PgSource, ReadWrite>,
        config: ConfigLoader,
        keys: SigningKeyService,
        client: BackChannelClient,
    ) -> Self {
        Self {
            db,
            config,
            keys,
            client,
        }
    }
}

/// Tell every application session `session_id` of `member_id` signed in to
/// that it ended. Unguarded: for the logout hook. Idempotent: an
/// application is told once, then forgotten. A failed delivery fails with a
/// retryable error once every application was tried.
pub struct SendBackChannelLogout {
    pub session_id: Uuid,
    pub member_id: Uuid,
}

impl Processor<SendBackChannelLogout> for BackChannelLogoutService {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: SendBackChannelLogout) -> Result<(), Error> {
        let session_id = input.session_id;
        let targets = self.db.process(SessionLogoutTargets { session_id }).await?;
        if targets.is_empty() {
            return Ok(());
        }
        let config = self
            .config
            .process(LoadConfig::<ApplicationConnectionConfig>::new())
            .await?;
        let key = self.keys.process(ActiveSigningKey).await?;
        let now = unix_secs(now_utc()?);
        let mut failed = false;
        for target in targets {
            let application_id = target.application_id;
            if let Some(uri) = target.backchannel_logout_uri {
                let claims = logout_token_claims(
                    config.issuer.as_str(),
                    input.member_id,
                    application_id,
                    session_id,
                    now,
                    Uuid::now_v7(),
                );
                let token = sign_rs256(key.id, &key.private_key, LOGOUT_TOKEN_TYPE, &claims)?;
                match self.client.deliver(&uri, &token).await {
                    Delivery::Delivered => {}
                    Delivery::Refused(status) => {
                        tracing::warn!(application = %application_id.0, status, "a back-channel logout was refused");
                    }
                    Delivery::Failed(reason) => {
                        tracing::warn!(application = %application_id.0, %reason, "a back-channel logout failed; it will be retried");
                        failed = true;
                        continue;
                    }
                }
            }
            self.db
                .process(DeleteSessionApplication {
                    session_id,
                    application_id,
                })
                .await?;
        }
        if failed {
            return Err(Error::Io(anyhow!("a back-channel logout delivery failed")));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_logout_token_names_the_session_and_the_event() {
        let member = Uuid::now_v7();
        let session = Uuid::now_v7();
        let application = ApplicationId(Uuid::now_v7());
        let claims = logout_token_claims(
            "https://id.example.com",
            member,
            application,
            session,
            1_000,
            Uuid::now_v7(),
        );
        assert_eq!(claims["sid"], session.to_string());
        assert_eq!(claims["sub"], member.to_string());
        assert_eq!(claims["aud"], application.0.to_string());
        assert_eq!(
            claims["exp"].as_i64().unwrap() - claims["iat"].as_i64().unwrap(),
            120
        );
        assert!(claims["events"][BACKCHANNEL_LOGOUT_EVENT].is_object());
        assert!(claims.get("nonce").is_none());
    }
}
