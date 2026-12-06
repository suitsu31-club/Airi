//! Business logic: the application registry ([`application`],
//! [`client_secret`]) and the rules an application's settings follow
//! ([`spec`]); the keys that sign tokens ([`signing_key`]) and the OIDC
//! documents ([`oidc_metadata`]); the sign-in and access gate in front of
//! every application ([`interaction`]); the authorization endpoint
//! ([`authorization`]) and its codes ([`authorization_code`]); the token,
//! revocation, introspection and userinfo endpoints ([`token`]) and the
//! claims about members they release ([`claims`]); RP-initiated logout
//! ([`logout`]) and back-channel logout ([`backchannel`]); forward-auth
//! for reverse proxies ([`forward_auth`]); what a signed-in member sees of
//! the applications ([`portal`]); outbound lifecycle webhooks
//! ([`webhook`]); SAML 2.0: the IdP metadata and SP metadata import
//! ([`saml`]), the certificates SAML messages are signed with
//! ([`saml_certificate`]), reading and writing those messages
//! ([`saml_message`]), sign-on ([`saml_sso`]) and single logout
//! ([`saml_slo`]).

pub mod application;
pub mod authorization;
pub mod authorization_code;
pub mod backchannel;
pub mod claims;
pub mod client_secret;
pub mod forward_auth;
pub mod interaction;
pub mod logout;
pub mod oidc_metadata;
pub mod portal;
pub mod saml;
pub mod saml_certificate;
pub mod saml_message;
pub mod saml_slo;
pub mod saml_sso;
pub mod signing_key;
pub mod spec;
pub mod token;
pub mod webhook;

use crate::entities::db::application::ApplicationId;
use crate::entities::redis::document::{CachedDocument, DOCUMENTS};
use crate::utils::time::utc;
use anyhow::anyhow;
use base::Error;
use base::entities::redis::RedisDb;
use kanau::processor::Processor;
use membership::entities::db::access_rule::ResourceKey;
use std::time::SystemTime;
use time::PrimitiveDateTime;
use wakuwaku::entity::ReadWrite;
use wakuwaku::entity::sqlx::transaction::{TxEnd, TxFlow};

/// The kind of an application's access rule in `membership`.
pub const APPLICATION_RESOURCE_KIND: &str = "connection.application";

/// The resource an application's access rule names.
pub fn application_resource(id: ApplicationId) -> ResourceKey {
    ResourceKey {
        kind: APPLICATION_RESOURCE_KIND.to_owned(),
        id: id.0,
    }
}

/// The cached public document `name` ([`DOCUMENTS`]), or `render`'s,
/// cached.
pub(crate) async fn cached_document(
    redis: &RedisDb<ReadWrite>,
    name: &str,
    render: impl Future<Output = Result<String, Error>>,
) -> Result<String, Error> {
    if let Some(cached) = redis.process(DOCUMENTS.get(name)).await? {
        return Ok(cached.body);
    }
    let body = render.await?;
    redis
        .process(DOCUMENTS.put(name, CachedDocument { body: body.clone() }))
        .await?;
    Ok(body)
}

/// Now, in UTC.
fn now_utc() -> Result<PrimitiveDateTime, Error> {
    utc(SystemTime::now()).ok_or_else(|| Error::Io(anyhow!("time out of range")))
}

/// The end of a flow that failed with `error`: roll back.
const fn rollback<F>(error: Error) -> TxEnd<F>
where
    F: TxFlow<Abort = Error, Report = ()>,
{
    TxEnd::Rollback {
        output: error,
        report: (),
    }
}

/// Run a query in a flow's `step` on the `mut` transaction `$tx`, and
/// evaluate to its output; on an error, end the flow with a rollback whose
/// output is the error.
macro_rules! try_run {
    ($tx:ident, $query:expr) => {{
        let (next, result) = $tx.run($query).await;
        $tx = next;
        match result {
            Ok(value) => value,
            Err(error) => {
                return $tx
                    .end(Self::End($crate::services::rollback(::base::Error::from(
                        error,
                    ))))
                    .await;
            }
        }
    }};
}

/// End a flow's `step` with a rollback whose output is `$error`.
macro_rules! bail {
    ($tx:ident, $error:expr) => {
        return $tx.end(Self::End($crate::services::rollback($error))).await
    };
}

use {bail, try_run};
