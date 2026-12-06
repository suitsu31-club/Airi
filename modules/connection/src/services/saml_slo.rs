//! `SamlLogoutService`: SAML 2.0 Single Logout, started by a service
//! provider.
//!
//! A service provider sends the browser to `/saml/slo` with a signed
//! `LogoutRequest` (HTTP-Redirect or HTTP-POST). When its NameID names the
//! member of the browser's session, the session ends at once; otherwise
//! (another member, or a transient NameID) the member confirms on the
//! sign-out page of RP-initiated logout
//! ([`logout`](crate::services::logout)), whose request (`lgr_…`) this
//! service writes. Either way the service provider then gets a signed
//! `LogoutResponse` at its registered single logout URL. Ending the
//! session ends its token grants and sends the back-channel logout tokens;
//! other SAML service providers are not told.
//!
//! | Request                                   | Answer                       |
//! |-------------------------------------------|------------------------------|
//! | unreadable, unsigned, expired, too large  | error page `invalid_request` |
//! | unknown `Issuer`                          | error page `unknown_client`  |
//! | its service provider has no logout URL    | error page `invalid_request` |

use crate::entities::db::saml_service_provider::{
    FindSamlServiceProviderByEntityId, NameIdFormat, SamlServiceProviderEntity,
};
use crate::entities::redis::logout::{LOGOUT_REQUESTS, LogoutRequestState};
use crate::entities::redis::saml::SamlInput;
use crate::services::authorization::request::ErrorPage;
use crate::services::claims::{
    ClaimSettings, ClaimsService, ClaimsTarget, EMAIL, GROUPS, MemberClaims, ROLES,
};
use crate::services::interaction::{BrowserSession, InteractionService, member_of};
use crate::services::logout::SIGN_OUT_PAGE;
use crate::services::saml_certificate::{ActiveSamlCredential, SamlCertificateService};
use crate::services::saml_message::{
    Logout, MAX_INPUT_BYTES, input_len, names_member, peek_issuer,
};
use crate::services::saml_sso::{SamlContext, SamlStep};
use crate::utils::token::{self, LOGOUT_REQUEST_PREFIX};
use auth::services::authenticate::Authenticator;
use auth::services::session::{EndCallerSession, SessionService};
use base::Error;
use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::services::access_rule::ResourceAccessService;
use rebac::Caller;
use saml_rs::constants::ParserType;
use std::time::SystemTime;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadOnly, ReadWrite};

/// Runs SAML logout requests.
#[derive(Clone)]
pub struct SamlLogoutService {
    db: Db<PgSource, ReadOnly>,
    redis: RedisDb<ReadWrite>,
    config: ConfigLoader,
    interaction: InteractionService,
    certificates: SamlCertificateService,
    claims: ClaimsService,
    sessions: SessionService,
}

impl SamlLogoutService {
    #[allow(
        clippy::too_many_arguments,
        reason = "one argument per dependency, as every service takes them"
    )]
    pub const fn new(
        db: Db<PgSource, ReadOnly>,
        redis: RedisDb<ReadWrite>,
        config: ConfigLoader,
        authenticator: Authenticator,
        access: ResourceAccessService,
        certificates: SamlCertificateService,
        claims: ClaimsService,
        sessions: SessionService,
    ) -> Self {
        Self {
            db,
            redis,
            config,
            interaction: InteractionService::new(authenticator, access),
            certificates,
            claims,
            sessions,
        }
    }
}

/// A request to `/saml/slo`: the `LogoutRequest` as the browser sent it,
/// and the session token of the browser's session cookie, if any.
pub struct BeginSamlLogout {
    pub input: SamlInput,
    pub session_token: Option<String>,
}

impl SamlLogoutService {
    /// Whether `name_id`, in the NameID format of `provider`, names the
    /// member `caller` is.
    async fn names_caller(
        &self,
        provider: &SamlServiceProviderEntity,
        name_id: Option<&str>,
        caller: &Caller,
    ) -> Result<bool, Error> {
        let Some(member) = member_of(caller) else {
            return Ok(false);
        };
        let format = provider.name_id_format;
        let email = if format == NameIdFormat::EmailAddress {
            self.claims
                .process(MemberClaims {
                    member: MemberId(member),
                    application: provider.application_id,
                    scopes: vec![EMAIL.to_owned()],
                    settings: ClaimSettings {
                        groups_claim: GROUPS.to_owned(),
                        roles_claim: ROLES.to_owned(),
                        group_filter: Vec::new(),
                        profile_in_id_token: false,
                    },
                    target: ClaimsTarget::UserInfo,
                })
                .await?
                .and_then(|claims| claims.get(EMAIL)?.as_str().map(str::to_owned))
        } else {
            None
        };
        Ok(names_member(format, name_id, member, email.as_deref()))
    }
}

impl Processor<BeginSamlLogout> for SamlLogoutService {
    type Output = SamlStep;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: BeginSamlLogout) -> Result<SamlStep, Error> {
        let context = SamlContext::load(&self.config).await?;
        let refused = |page| Ok(SamlStep::Redirect(context.error_page(page)));
        if input_len(&input.input) > MAX_INPUT_BYTES {
            return refused(ErrorPage::InvalidRequest);
        }
        let Some(entity_id) = peek_issuer(&input.input, ParserType::LogoutRequest) else {
            return refused(ErrorPage::InvalidRequest);
        };
        let provider = self
            .db
            .process(FindSamlServiceProviderByEntityId { entity_id })
            .await?;
        let Some(provider) = provider else {
            return refused(ErrorPage::UnknownClient);
        };
        if provider.slo_url.is_none() {
            return refused(ErrorPage::InvalidRequest);
        }
        let credential = self.certificates.process(ActiveSamlCredential).await?;
        let logout = match Logout::open(
            &context.issuer,
            &credential,
            &provider,
            &input.input,
            SystemTime::now(),
        ) {
            Ok(logout) => logout,
            Err(error) => {
                tracing::debug!(%error, "refused a SAML logout request");
                return refused(ErrorPage::InvalidRequest);
            }
        };
        let response = logout.respond(provider.slo_binding)?;
        let name_id = logout.name_id().map(str::to_owned);
        drop(logout);
        let caller = self
            .interaction
            .process(BrowserSession {
                session_token: input.session_token,
            })
            .await?;
        let Some(caller) = caller else {
            return Ok(SamlStep::Deliver(response));
        };
        if self
            .names_caller(&provider, name_id.as_deref(), &caller)
            .await?
        {
            self.sessions.process(EndCallerSession { caller }).await?;
            return Ok(SamlStep::Deliver(response));
        }
        let id = token::generate(LOGOUT_REQUEST_PREFIX);
        let location = context.hold(&self.redis, response).await?;
        self.redis
            .process(LOGOUT_REQUESTS.put(
                &token::hash(&id),
                LogoutRequestState {
                    session_id: caller.credential(),
                    application_id: Some(provider.application_id.0),
                    location,
                },
            ))
            .await?;
        Ok(SamlStep::Redirect(context.page(SIGN_OUT_PAGE, &id)))
    }
}
