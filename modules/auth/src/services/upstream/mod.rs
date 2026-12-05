//! `UpstreamService`: signing in through an upstream provider (OAuth 2.0 or
//! OpenID Connect), and the accounts a member links.
//!
//! **An authorization** is the authorization code flow with PKCE (`S256`),
//! `state`, and `nonce` for OpenID Connect. Beginning one
//! ([`BeginUpstreamSignIn`], [`BeginUpstreamLink`]) stores what finishing it
//! needs in Redis under the hash of its `state`, and returns the URL to send
//! the browser to with a *browser binding*: a value only the web server's
//! answer carries, which it sets as a cookie in the browser that asked. The
//! provider sends the browser back to `@auth/upstream`'s `redirect_uri`,
//! the `http` listener's callback, which finishes it ([`FinishUpstream`]):
//! only for a `state` that is waiting, only once, and only for the browser
//! that holds its binding (RFC 6749 §10.12), whatever the `state`. It
//! exchanges the code, reads the profile (an OpenID Connect ID token is
//! checked against the request's nonce), drops the provider's tokens, and
//! sends the browser back to the page that began it, with how it ended
//! ([`CallbackOutcome`]).
//!
//! **Signing in** follows the flow's sequence like every method: the
//! callback begins the attempt ([`ResumeAttempt`], by the hash of the flow's
//! ID the authorization kept), checks the account, and reports the member
//! it is linked to ([`ReportFactor`]). An account with no link signs nobody
//! in, except:
//!
//! - with an invitation: an invited member enrolling the account as its
//!   first credential ([`Enrolment`], the member `RedeemInvitation` handed
//!   over, so the site's register mode decides) is linked to it, made
//!   active with the names it picked, and signed in;
//! - through a verified address, when the provider allows it
//!   (`link_by_verified_email`, off by default): the active member who has
//!   the account's address verified in the directory, when the provider
//!   says it verified it too. An address either side hasn't verified links
//!   nothing.
//!
//! **Linking** an account to a signed-in member ([`BeginUpstreamLink`])
//! needs a step-up, like every credential change. An account links to one
//! member only. Unlinking ([`UnlinkUpstreamIdentity`]) can't remove the
//! member's last way to sign in: its last link goes only while it has a
//! passkey or a password.

pub mod protocol;
pub mod provider;

use crate::config::UpstreamConfig;
use crate::entities::db::passkey::{LockPasskeysOfMember, PasskeyEntity};
use crate::entities::db::password::{FindPassword, PasswordEntity};
use crate::entities::db::upstream_identity::{
    DeleteUpstreamIdentity, FindUpstreamIdentity, InsertUpstreamIdentity,
    ListUpstreamIdentitiesOfMember, LockUpstreamIdentitiesOfMember, RecordUpstreamIdentityUse,
    UpstreamIdentityEntity,
};
use crate::entities::db::upstream_provider::{
    FindUpstreamProvider, ListUpstreamProviders, UpstreamKind, UpstreamProviderEntity,
    UpstreamProviderId,
};
use crate::entities::redis::upstream::{
    AUTHORIZATIONS, PendingAuthorization, PendingEnrolment, UpstreamPurpose,
};
use crate::services::sign_in::{
    FindStep, Outcome, ReportFactor, Reported, ResumeAttempt, SignInError, SignInService,
};
use crate::services::{OwnGuard, SteppedUpGuard, now_utc};
use crate::utils::method::SignInMethod;
use crate::utils::return_target;
use crate::utils::token::{self, TokenHash, UPSTREAM_BINDING_PREFIX, UPSTREAM_STATE_PREFIX};
use crate::utils::upstream::{
    CallbackOutcome, callback_location, identity_label, is_secure_endpoint, pkce_challenge,
    random_value,
};
use anyhow::anyhow;
use base::Error;
use base::config::SiteMetadataConfig;
use base::entities::redis::RedisDb;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use membership::services::member::{ActivateMember, MemberId, MemberService, MemberState};
use membership::services::query::{
    FindMemberNames, FindRecipient, FindSignInMember, MembershipQueryService, RecipientState,
};
use membership::utils::text::{
    VALID_DISPLAY_NAME, VALID_USERNAME, ValidDisplayName, ValidUsername,
};
use protocol::{ProviderClient, ProviderError, UpstreamProfile};
use provider::client_secret;
use rebac::Subject;
use sqlx::Postgres;
use std::net::IpAddr;
use std::sync::Arc;
use time::PrimitiveDateTime;
use type_safe_data::encryption::Key256;
use type_safe_data::mail::EmailAddress;
use url::Url;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::sqlx::transaction::{
    Either, Transaction, Tx, TxEnd, TxFlow, TxOutput, TxState,
};
use wakuwaku::entity::{Db, ReadWrite, tx_effect};
use wakuwaku::proof::{Proven, ValidateError};

/// Signs in through upstream providers, and links and unlinks accounts.
#[derive(Clone)]
pub struct UpstreamService {
    db: Db<PgSource, ReadWrite>,
    redis: RedisDb<ReadWrite>,
    config: ConfigLoader,
    sign_in: SignInService,
    membership: MembershipQueryService,
    members: MemberService,
    client: ProviderClient,
    secret_key: Option<Arc<Key256>>,
}

impl UpstreamService {
    /// `secret_key` is `MAILER_SECRET_KEY`, which decrypts the client
    /// secrets; without it no authorization begins.
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        db: Db<PgSource, ReadWrite>,
        redis: RedisDb<ReadWrite>,
        config: ConfigLoader,
        sign_in: SignInService,
        membership: MembershipQueryService,
        members: MemberService,
        client: ProviderClient,
        secret_key: Option<Arc<Key256>>,
    ) -> Self {
        Self {
            db,
            redis,
            config,
            sign_in,
            membership,
            members,
            client,
            secret_key,
        }
    }
}

/// Why an upstream operation was refused.
#[derive(Debug, thiserror::Error)]
pub enum UpstreamError {
    /// An account is linked through the provider: disable it instead.
    #[error("an account is linked through the provider")]
    ProviderInUse,
    /// Unlinking the account would leave its member no way to sign in.
    #[error("the last way to sign in can't be removed")]
    LastSignInMethod,
    #[error(transparent)]
    SignIn(#[from] SignInError),
    #[error(transparent)]
    Internal(#[from] Error),
}

impl From<sqlx::Error> for UpstreamError {
    fn from(error: sqlx::Error) -> Self {
        Self::Internal(error.into())
    }
}

impl From<redis::RedisError> for UpstreamError {
    fn from(error: redis::RedisError) -> Self {
        Self::Internal(error.into())
    }
}

impl From<UpstreamError> for tonic::Status {
    fn from(error: UpstreamError) -> Self {
        match error {
            UpstreamError::ProviderInUse => {
                tonic::Status::failed_precondition("an account is linked through the provider")
            }
            UpstreamError::LastSignInMethod => {
                tonic::Status::failed_precondition("the last way to sign in can't be removed")
            }
            UpstreamError::SignIn(error) => error.into(),
            UpstreamError::Internal(error) => error.into(),
        }
    }
}

/// Logs a refusal at `debug` and a failure at `error`, like the sign-in
/// flow; the flow logs its own.
fn logged<T>(result: Result<T, UpstreamError>) -> Result<T, UpstreamError> {
    match &result {
        Err(UpstreamError::Internal(error)) => {
            tracing::error!(%error, "an upstream operation failed");
        }
        Err(UpstreamError::SignIn(_)) | Ok(_) => {}
        Err(refusal) => tracing::debug!(%refusal, "refused an upstream operation"),
    }
    result
}

/// A provider the sign-in page offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderSummary {
    pub id: UpstreamProviderId,
    pub kind: UpstreamKind,
    pub display_name: String,
}

/// The enabled providers, oldest first.
#[derive(Debug, Clone, Copy)]
pub struct ListSignInProviders;

/// An invited member enrolling an upstream account as its first
/// credential, with the names it picked: `username` is required unless its
/// invitation fixed one, and may then only repeat it; `display_name`
/// defaults to its invitation's, then to the account's name at the
/// provider, then to the username.
#[derive(Debug)]
pub struct Enrolment {
    /// The member `RedeemInvitation` handed over.
    pub member: MemberId,
    pub username: Option<Proven<String, ValidUsername>>,
    pub display_name: Option<Proven<String, ValidDisplayName>>,
}

/// Begin an authorization at `provider` for the sign-in `flow`, whose step
/// must offer `upstream` ([`SignInError::MethodNotOffered`] otherwise).
/// `return_to` is the page the callback sends the browser back to; `ip`
/// the visitor's address, as the web server saw it. `NotFound` for an
/// unknown or disabled provider; `InvalidInput` for a `return_to` off the
/// web origin, or an enrolment of a member that isn't invited or lacks a
/// username.
#[derive(Debug)]
pub struct BeginUpstreamSignIn {
    pub flow: String,
    pub provider: UpstreamProviderId,
    pub return_to: String,
    pub enrolment: Option<Enrolment>,
    pub ip: IpAddr,
}

/// Begin an authorization at `provider` that links the account to the
/// guard's member. Errors as [`BeginUpstreamSignIn`]'s.
#[derive(Debug)]
pub struct BeginUpstreamLink {
    pub guard: SteppedUpGuard,
    pub provider: UpstreamProviderId,
    pub return_to: String,
}

/// An authorization that began.
#[derive(Debug)]
pub struct Authorization {
    /// Where to send the browser: the provider's authorization endpoint.
    pub url: String,
    /// The browser binding: set it as the binding cookie in the browser
    /// that asked, and nowhere else. Shown only here.
    pub binding: String,
}

/// The provider's redirect back to the callback: its query parameters, and
/// the browser binding the request's cookie holds. The output is where to
/// send the browser: always the web origin.
#[derive(Debug, Default)]
pub struct FinishUpstream {
    pub state: Option<String>,
    pub code: Option<String>,
    pub error: Option<String>,
    /// The `iss` parameter (RFC 9207), which an OpenID provider may add.
    pub iss: Option<String>,
    pub binding: Option<String>,
}

/// An upstream account linked to a member, as its member sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityView {
    pub id: Uuid,
    pub provider_id: UpstreamProviderId,
    pub provider_kind: UpstreamKind,
    pub provider_display_name: String,
    /// What the provider called the account at its last sign-in.
    pub label: Option<String>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC. `None`: never used to sign in since it was linked.
    pub last_used_at: Option<PrimitiveDateTime>,
}

/// The guard's member's linked accounts, oldest first.
#[derive(Debug)]
pub struct ListUpstreamIdentities {
    pub guard: OwnGuard,
}

/// Unlink `identity` of the guard's member. `NotFound` if it has no such
/// link; [`UpstreamError::LastSignInMethod`] for its last way to sign in.
#[derive(Debug)]
pub struct UnlinkUpstreamIdentity {
    pub guard: SteppedUpGuard,
    pub identity: Uuid,
}

/// A provider that failed, or answered what this client refuses.
fn provider_failure(error: ProviderError) -> Error {
    Error::Io(anyhow!(error))
}

/// `text` proven by `verifier`; a denial is `InvalidInput`.
fn proven<P>(
    verifier: &wakuwaku::proof::PureVerifier<String, P, str>,
    text: String,
) -> Result<Proven<String, P>, Error> {
    verifier.prove(text).map_err(|error| match error {
        ValidateError::Deny(_) => Error::InvalidInput,
        ValidateError::IoError(never) => match never {},
    })
}

impl UpstreamService {
    async fn site(&self) -> Result<SiteMetadataConfig, Error> {
        self.config
            .process(LoadConfig::<SiteMetadataConfig>::new())
            .await
    }

    /// `@auth/upstream`'s redirection URI, if the binding cookie reaches
    /// it: on the host of `site`'s web origin, over https (or http on a
    /// loopback host).
    async fn redirect_uri(&self, site: &SiteMetadataConfig) -> Result<String, Error> {
        let config = self
            .config
            .process(LoadConfig::<UpstreamConfig>::new())
            .await?;
        let uri = Url::parse(&config.redirect_uri).ok();
        let origin = Url::parse(site.web_origin.as_str()).ok();
        match (uri, origin) {
            (Some(uri), Some(origin))
                if is_secure_endpoint(&uri) && uri.host_str() == origin.host_str() =>
            {
                Ok(config.redirect_uri)
            }
            _ => Err(Error::BusinessPanic(anyhow!(
                "@auth/upstream redirect_uri {:?} must be an https URL on the host of web_origin {}",
                config.redirect_uri,
                site.web_origin.as_str()
            ))),
        }
    }

    /// Provider `id`, if it exists and is enabled.
    async fn enabled_provider(
        &self,
        id: UpstreamProviderId,
    ) -> Result<UpstreamProviderEntity, Error> {
        self.db
            .process(FindUpstreamProvider { id })
            .await?
            .filter(|provider| provider.enabled)
            .ok_or(Error::NotFound)
    }

    /// Begin an authorization at `provider` for `purpose`, returning to
    /// `return_to` (a page of `site`'s web origin).
    async fn authorize(
        &self,
        provider: UpstreamProviderId,
        site: &SiteMetadataConfig,
        return_to: &str,
        purpose: UpstreamPurpose,
    ) -> Result<Authorization, UpstreamError> {
        let return_to =
            return_target::normalize(&site.web_origin, return_to).ok_or(Error::InvalidInput)?;
        let provider = self.enabled_provider(provider).await?;
        // Fails now, rather than at the callback, without a key or with the
        // wrong one.
        client_secret(self.secret_key.as_deref(), &provider)?;
        let redirect_uri = self.redirect_uri(site).await?;
        let endpoints = self
            .client
            .endpoints(provider.kind, provider.issuer.as_deref())
            .await
            .map_err(provider_failure)?;
        let state = token::generate(UPSTREAM_STATE_PREFIX);
        let binding = token::generate(UPSTREAM_BINDING_PREFIX);
        let code_verifier = random_value();
        let nonce = endpoints.finish.issuer.is_some().then(random_value);
        let url = ProviderClient::authorization_url(
            &endpoints,
            &provider.client_id,
            &redirect_uri,
            &state,
            &pkce_challenge(&code_verifier),
            nonce.as_deref(),
        );
        self.redis
            .process(AUTHORIZATIONS.put(
                &token::hash(&state),
                PendingAuthorization {
                    provider_id: provider.id.0,
                    binding: token::hash(&binding).0,
                    code_verifier,
                    nonce,
                    endpoints: endpoints.finish,
                    redirect_uri,
                    return_to,
                    purpose,
                },
            ))
            .await?;
        Ok(Authorization {
            url: url.into(),
            binding,
        })
    }

    /// `enrolment`, if its member can enrol: invited, with a username.
    async fn check_enrolment(&self, enrolment: Enrolment) -> Result<PendingEnrolment, Error> {
        let member = enrolment.member;
        let recipient = self
            .membership
            .process(FindRecipient {
                subject: Subject::Member(member.0),
            })
            .await?
            .ok_or(Error::NotFound)?;
        if recipient.state != RecipientState::Member(MemberState::Invited) {
            return Err(Error::InvalidInput);
        }
        let names = self
            .membership
            .process(FindMemberNames { member })
            .await?
            .ok_or(Error::NotFound)?;
        let picked = enrolment.username.as_ref().map(|name| name.subject());
        match (names.username.as_ref(), picked) {
            (Some(fixed), Some(picked)) if fixed != picked => return Err(Error::InvalidInput),
            (None, None) => return Err(Error::InvalidInput),
            _ => {}
        }
        Ok(PendingEnrolment {
            member: member.0,
            username: enrolment.username.map(|name| name.subject().clone()),
            display_name: enrolment.display_name.map(|name| name.subject().clone()),
        })
    }

    async fn begin_sign_in(
        &self,
        input: BeginUpstreamSignIn,
    ) -> Result<Authorization, UpstreamError> {
        let site = self.site().await?;
        let step = self
            .sign_in
            .process(FindStep {
                flow: input.flow.clone(),
            })
            .await?;
        if !step.methods().contains(&SignInMethod::Upstream) {
            return Err(SignInError::MethodNotOffered.into());
        }
        let enrolment = match input.enrolment {
            Some(enrolment) => Some(self.check_enrolment(enrolment).await?),
            None => None,
        };
        let purpose = UpstreamPurpose::SignIn {
            flow: token::hash(&input.flow).0,
            ip: input.ip.to_string(),
            enrolment,
        };
        self.authorize(input.provider, &site, &input.return_to, purpose)
            .await
    }

    async fn begin_link(&self, input: BeginUpstreamLink) -> Result<Authorization, UpstreamError> {
        let site = self.site().await?;
        let member = input.guard.subject().object.0;
        let purpose = UpstreamPurpose::Link { member: member.0 };
        self.authorize(input.provider, &site, &input.return_to, purpose)
            .await
    }

    async fn finish(&self, input: FinishUpstream) -> Result<String, Error> {
        let site = self.site().await?;
        let home = |outcome| callback_location(&site.web_origin, "/", outcome);
        let Some(state) = input.state.as_deref().filter(|state| state.len() <= 64) else {
            return Ok(home(CallbackOutcome::Failed));
        };
        let key = token::hash(state);
        let Some(pending) = self.redis.process(AUTHORIZATIONS.get(&key)).await? else {
            tracing::debug!("an upstream callback named no authorization in progress");
            return Ok(home(CallbackOutcome::Failed));
        };
        // RFC 6749 §10.12: a `state` alone finishes nothing; the browser
        // must be the one that began it. Checked before the authorization
        // is used up, so a callback forced on another browser leaves it for
        // its own.
        let bound = input
            .binding
            .as_deref()
            .is_some_and(|binding| token::hash(binding).0 == pending.binding);
        if !bound {
            tracing::warn!("refused an upstream callback in a browser that didn't begin it");
            return Ok(home(CallbackOutcome::Failed));
        }
        // Single use: of two callbacks, only the one that removes it goes on.
        if !self.redis.process(AUTHORIZATIONS.remove(&key)).await? {
            return Ok(home(CallbackOutcome::Failed));
        }
        let outcome = match self.settle(&input, &pending).await {
            Ok(outcome) => outcome,
            Err(error) => {
                tracing::error!(%error, "an upstream callback failed");
                CallbackOutcome::Failed
            }
        };
        Ok(callback_location(
            &site.web_origin,
            &pending.return_to,
            outcome,
        ))
    }

    /// Finish the authorization `pending` with the provider's answer.
    async fn settle(
        &self,
        input: &FinishUpstream,
        pending: &PendingAuthorization,
    ) -> Result<CallbackOutcome, Error> {
        // RFC 9207: an answer from another provider than the one asked.
        if let (Some(iss), Some(expected)) = (&input.iss, &pending.endpoints.issuer)
            && iss != expected
        {
            tracing::warn!("refused an upstream callback naming another issuer");
            return Ok(CallbackOutcome::Failed);
        }
        if let Some(error) = &input.error {
            tracing::debug!(%error, "the upstream provider answered with an error");
            return Ok(if error == "access_denied" {
                CallbackOutcome::Cancelled
            } else {
                CallbackOutcome::Failed
            });
        }
        let Some(code) = input.code.as_deref() else {
            return Ok(CallbackOutcome::Failed);
        };
        let Some(provider) = self
            .db
            .process(FindUpstreamProvider {
                id: UpstreamProviderId(pending.provider_id),
            })
            .await?
            .filter(|provider| provider.enabled)
        else {
            return Ok(CallbackOutcome::Failed);
        };
        match &pending.purpose {
            UpstreamPurpose::SignIn {
                flow,
                ip,
                enrolment,
            } => {
                let ip = ip
                    .parse()
                    .map_err(|_| Error::BusinessPanic(anyhow!("a stored client address {ip:?}")))?;
                self.finish_sign_in(
                    &provider,
                    pending,
                    code,
                    TokenHash(*flow),
                    ip,
                    enrolment.as_ref(),
                )
                .await
            }
            UpstreamPurpose::Link { member } => {
                self.finish_link(&provider, pending, code, MemberId(*member))
                    .await
            }
        }
    }

    /// Exchange `code` and read the account's profile; `None` when the
    /// provider refused or answered what this client refuses.
    async fn profile(
        &self,
        provider: &UpstreamProviderEntity,
        pending: &PendingAuthorization,
        code: &str,
    ) -> Result<Option<UpstreamProfile>, Error> {
        let secret = client_secret(self.secret_key.as_deref(), provider)?;
        let finished = self
            .client
            .finish(
                provider.kind,
                &pending.endpoints,
                &provider.client_id,
                &secret,
                &pending.redirect_uri,
                code,
                &pending.code_verifier,
                pending.nonce.as_deref(),
            )
            .await;
        match finished {
            Ok(profile) if (1..=255).contains(&profile.subject.len()) => Ok(Some(profile)),
            Ok(_) => {
                tracing::warn!(provider = %provider.id.0, "an upstream account's subject is out of bounds");
                Ok(None)
            }
            Err(error) => {
                tracing::warn!(%error, provider = %provider.id.0, "an upstream provider's answer was refused");
                Ok(None)
            }
        }
    }

    /// Link the account of `profile` at `provider` to `member`; the link's
    /// ID, or `None` when the account is linked already.
    async fn link(
        &self,
        provider: UpstreamProviderId,
        profile: &UpstreamProfile,
        member: MemberId,
    ) -> Result<Option<Uuid>, Error> {
        let inserted = self
            .db
            .process(InsertUpstreamIdentity {
                id: Uuid::now_v7(),
                provider_id: provider,
                subject: profile.subject.clone(),
                member_id: member,
                label: profile.label.as_deref().and_then(identity_label),
                at: now_utc()?,
            })
            .await;
        match inserted {
            Ok(row) => Ok(Some(row.id)),
            Err(sqlx::Error::Database(db)) if db.is_unique_violation() => Ok(None),
            Err(sqlx::Error::Database(db)) if db.is_foreign_key_violation() => Err(Error::NotFound),
            Err(error) => Err(error.into()),
        }
    }

    /// The active member a first sign-in links to through the account's
    /// address, when `provider` allows it and both sides verified it.
    async fn link_by_email(
        &self,
        provider: &UpstreamProviderEntity,
        profile: &UpstreamProfile,
    ) -> Result<Option<MemberId>, Error> {
        if !provider.link_by_verified_email || !profile.email_verified {
            return Ok(None);
        }
        let Some(email) = profile.email.as_deref().and_then(EmailAddress::new) else {
            return Ok(None);
        };
        // An address always holds `@` and a username never does, so this
        // finds the member with the address verified, and no one else.
        let Some(member) = self
            .membership
            .process(FindSignInMember {
                identifier: email.as_str().to_owned(),
            })
            .await?
        else {
            return Ok(None);
        };
        Ok(self
            .link(provider.id, profile, member)
            .await?
            .map(|_| member))
    }

    /// Make the member of `enrolment` active, unless it is already.
    async fn activate(
        &self,
        enrolment: &PendingEnrolment,
        profile: &UpstreamProfile,
    ) -> Result<(), Error> {
        let member = MemberId(enrolment.member);
        let recipient = self
            .membership
            .process(FindRecipient {
                subject: Subject::Member(member.0),
            })
            .await?
            .ok_or(Error::NotFound)?;
        match recipient.state {
            RecipientState::Member(MemberState::Invited) => {}
            // An enrolment tried again after its activation went through.
            RecipientState::Member(MemberState::Active) => return Ok(()),
            _ => return Err(Error::InvalidInput),
        }
        let names = self
            .membership
            .process(FindMemberNames { member })
            .await?
            .ok_or(Error::NotFound)?;
        let username = enrolment
            .username
            .clone()
            .map(|name| proven(&VALID_USERNAME, name))
            .transpose()?;
        let display_name = match (&enrolment.display_name, &names.display_name) {
            (Some(picked), _) => Some(proven(&VALID_DISPLAY_NAME, picked.clone())?),
            (None, Some(_)) => None,
            // Neither picked nor set: the account's name, else the username.
            (None, None) => profile
                .name
                .clone()
                .and_then(|name| VALID_DISPLAY_NAME.prove(name).ok())
                .or_else(|| {
                    username
                        .as_ref()
                        .map(|name| name.subject())
                        .or(names.username.as_ref())
                        .and_then(|name| VALID_DISPLAY_NAME.prove(name.clone()).ok())
                }),
        };
        self.members
            .process(ActivateMember {
                member,
                username,
                display_name,
            })
            .await?;
        Ok(())
    }

    async fn finish_sign_in(
        &self,
        provider: &UpstreamProviderEntity,
        pending: &PendingAuthorization,
        code: &str,
        flow: TokenHash,
        ip: IpAddr,
        enrolment: Option<&PendingEnrolment>,
    ) -> Result<CallbackOutcome, Error> {
        let attempt = match self
            .sign_in
            .process(ResumeAttempt {
                flow,
                method: SignInMethod::Upstream,
                ip,
            })
            .await
        {
            Ok(attempt) => attempt,
            Err(SignInError::Internal(error)) => return Err(error),
            // The flow ran out, or is past its limits; it logged why.
            Err(_) => return Ok(CallbackOutcome::Failed),
        };
        let Some(profile) = self.profile(provider, pending, code).await? else {
            return Ok(CallbackOutcome::Failed);
        };
        let identity = self
            .db
            .process(FindUpstreamIdentity {
                provider_id: provider.id,
                subject: profile.subject.clone(),
            })
            .await?;
        let member = match (identity, enrolment) {
            (Some(identity), Some(enrolment)) if identity.member_id.0 != enrolment.member => {
                return Ok(CallbackOutcome::Taken);
            }
            (Some(identity), enrolment) => {
                if let Some(enrolment) = enrolment {
                    self.activate(enrolment, &profile).await?;
                }
                self.db
                    .process(RecordUpstreamIdentityUse {
                        id: identity.id,
                        label: profile.label.as_deref().and_then(identity_label),
                        at: now_utc()?,
                    })
                    .await?;
                Some(identity.member_id)
            }
            (None, Some(enrolment)) => {
                let member = MemberId(enrolment.member);
                let Some(link) = self.link(provider.id, &profile, member).await? else {
                    return Ok(CallbackOutcome::Taken);
                };
                if let Err(error) = self.activate(enrolment, &profile).await {
                    // The member stays invited: unlink, so the invitation
                    // can be tried again.
                    self.db.process(DeleteUpstreamIdentity { id: link }).await?;
                    return Err(error);
                }
                Some(member)
            }
            (None, None) => self.link_by_email(provider, &profile).await?,
        };
        let outcome = member.map_or(Outcome::Failed, Outcome::Verified);
        match self
            .sign_in
            .process(ReportFactor { attempt, outcome })
            .await
        {
            Ok(Reported::Accepted(_)) => Ok(CallbackOutcome::Accepted),
            Ok(Reported::Rejected) => Ok(CallbackOutcome::Rejected),
            Err(SignInError::Internal(error)) => Err(error),
            Err(_) => Ok(CallbackOutcome::Failed),
        }
    }

    async fn finish_link(
        &self,
        provider: &UpstreamProviderEntity,
        pending: &PendingAuthorization,
        code: &str,
        member: MemberId,
    ) -> Result<CallbackOutcome, Error> {
        let Some(profile) = self.profile(provider, pending, code).await? else {
            return Ok(CallbackOutcome::Failed);
        };
        let identity = self
            .db
            .process(FindUpstreamIdentity {
                provider_id: provider.id,
                subject: profile.subject.clone(),
            })
            .await?;
        Ok(match identity {
            Some(identity) if identity.member_id == member => CallbackOutcome::Accepted,
            Some(_) => CallbackOutcome::Taken,
            None => match self.link(provider.id, &profile, member).await? {
                Some(_) => CallbackOutcome::Accepted,
                None => CallbackOutcome::Taken,
            },
        })
    }

    async fn list_identities(&self, member: MemberId) -> Result<Vec<IdentityView>, Error> {
        let rows = self
            .db
            .process(ListUpstreamIdentitiesOfMember { member_id: member })
            .await?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let providers = self.db.process(ListUpstreamProviders).await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| {
                // A provider is never deleted while an identity is linked.
                let provider = providers.iter().find(|p| p.id == row.provider_id)?;
                Some(IdentityView {
                    id: row.id,
                    provider_id: row.provider_id,
                    provider_kind: provider.kind,
                    provider_display_name: provider.display_name.clone(),
                    label: row.label,
                    created_at: row.created_at,
                    last_used_at: row.last_used_at,
                })
            })
            .collect())
    }
}

/// An unlink, from locking the member's ways to sign in to deleting one.
enum UnlinkFlow {
    Start { member: MemberId, identity: Uuid },
    End(TxEnd<UnlinkFlow>),
}

tx_effect! {
    enum UnlinkEffect { write PasskeyEntity, write UpstreamIdentityEntity, read PasswordEntity }
}

impl From<TxEnd<UnlinkFlow>> for UnlinkFlow {
    fn from(end: TxEnd<UnlinkFlow>) -> Self {
        Self::End(end)
    }
}

const fn refuse(error: UpstreamError) -> UnlinkFlow {
    UnlinkFlow::End(TxEnd::Rollback {
        output: error,
        report: (),
    })
}

impl TxFlow for UnlinkFlow {
    type Capability = UnlinkEffect;
    type Database = Postgres;
    type Commit = ();
    type Abort = UpstreamError;
    type Report = ();

    async fn step(tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let (member, identity) = match state {
            Self::Start { member, identity } => (member, identity),
            end @ Self::End(_) => return tx.end(end).await,
        };
        // The passkeys first, in the order a passkey removal locks them, so
        // a removal and an unlink at once can't take the last two ways.
        let (tx, passkeys) = tx.run(LockPasskeysOfMember { member_id: member }).await;
        let passkeys = match passkeys {
            Ok(passkeys) => passkeys,
            Err(error) => return tx.end(refuse(error.into())).await,
        };
        let (mut tx, linked) = tx
            .run(LockUpstreamIdentitiesOfMember { member_id: member })
            .await;
        let linked = match linked {
            Ok(linked) => linked,
            Err(error) => return tx.end(refuse(error.into())).await,
        };
        if !linked.contains(&identity) {
            return tx.end(refuse(Error::NotFound.into())).await;
        }
        if linked.len() < 2 && passkeys.is_empty() {
            // A password is never removed, so it needs no lock.
            let (next, password) = tx.run(FindPassword { member_id: member }).await;
            tx = next;
            match password {
                Ok(Some(_)) => {}
                Ok(None) => return tx.end(refuse(UpstreamError::LastSignInMethod)).await,
                Err(error) => return tx.end(refuse(error.into())).await,
            }
        }
        let (tx, deleted) = tx.run(DeleteUpstreamIdentity { id: identity }).await;
        let end = match deleted {
            Ok(()) => Self::End(TxEnd::Commit {
                output: (),
                report: (),
            }),
            Err(error) => refuse(error.into()),
        };
        tx.end(end).await
    }

    fn finished(self) -> Either<Self, TxEnd<Self>> {
        match self {
            Self::End(end) => Either::Right(end),
            state => Either::Left(state),
        }
    }
}

impl Processor<ListSignInProviders> for UpstreamService {
    type Output = Vec<ProviderSummary>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _input: ListSignInProviders) -> Result<Vec<ProviderSummary>, Error> {
        let rows = self.db.process(ListUpstreamProviders).await?;
        Ok(rows
            .into_iter()
            .filter(|provider| provider.enabled)
            .map(|provider| ProviderSummary {
                id: provider.id,
                kind: provider.kind,
                display_name: provider.display_name,
            })
            .collect())
    }
}

impl Processor<BeginUpstreamSignIn> for UpstreamService {
    type Output = Authorization;
    type Error = UpstreamError;

    // No `err` here or below: `logged` reports refusals at `debug`.
    #[tracing::instrument(skip_all)]
    async fn process(&self, input: BeginUpstreamSignIn) -> Result<Authorization, UpstreamError> {
        logged(self.begin_sign_in(input).await)
    }
}

impl Processor<BeginUpstreamLink> for UpstreamService {
    type Output = Authorization;
    type Error = UpstreamError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: BeginUpstreamLink) -> Result<Authorization, UpstreamError> {
        logged(self.begin_link(input).await)
    }
}

impl Processor<FinishUpstream> for UpstreamService {
    type Output = String;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: FinishUpstream) -> Result<String, Error> {
        self.finish(input).await
    }
}

impl Processor<ListUpstreamIdentities> for UpstreamService {
    type Output = Vec<IdentityView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ListUpstreamIdentities) -> Result<Vec<IdentityView>, Error> {
        self.list_identities(input.guard.subject().object.0).await
    }
}

impl Processor<UnlinkUpstreamIdentity> for UpstreamService {
    type Output = ();
    type Error = UpstreamError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: UnlinkUpstreamIdentity) -> Result<(), UpstreamError> {
        let outcome = self
            .db
            .process(Transaction(UnlinkFlow::Start {
                member: input.guard.subject().object.0,
                identity: input.identity,
            }))
            .await;
        logged(match outcome {
            Ok(TxOutput::Committed(())) => Ok(()),
            Ok(TxOutput::RolledBack(error)) => Err(error),
            Err(error) => Err(Error::from(error).into()),
        })
    }
}
