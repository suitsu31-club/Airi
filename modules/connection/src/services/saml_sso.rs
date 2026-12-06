//! `SamlSsoService`: SAML 2.0 Web Browser SSO, started by the service
//! provider.
//!
//! A service provider sends the browser to `/saml/sso` with an
//! `AuthnRequest` (HTTP-Redirect or HTTP-POST). The request is read with
//! the settings of the service provider its `Issuer` names
//! ([`saml_message`](crate::services::saml_message)), then goes through the
//! same sign-in and access gate as an OIDC authorization request
//! ([`interaction`](crate::services::interaction)), and is answered with a
//! signed `Response` the browser posts to the assertion consumer service.
//! Sign-on started by this identity provider is not offered.
//!
//! Where the member must act, the request waits in Redis under its ID
//! (`smr_…`) and the browser goes to the page of the web frontend an OIDC
//! request would go to; the pages tell the two apart by the ID's prefix
//! and answer through the same `edge` RPCs. A response that is ready after
//! a page waits under its own ID (`smd_…`) for the browser to fetch it at
//! `/saml/deliver`.
//!
//! | Request                   | Answer                                         |
//! |---------------------------|------------------------------------------------|
//! | unreadable, or too large  | error page `invalid_request`                   |
//! | unknown `Issuer`          | error page `unknown_client`                    |
//! | unregistered ACS          | error page `invalid_redirect_uri`              |
//! | the member must sign in   | sign-in page; `NoPassive` if `IsPassive`       |
//! | the member is not admitted| denied page; `RequestDenied` if `IsPassive`    |
//! | the member gave up        | `RequestDenied`                                |

use crate::config::{ApplicationConnectionConfig, Issuer};
use crate::entities::db::application::{ApplicationId, FindApplication};
use crate::entities::db::saml_attribute::SamlAttributesOf;
use crate::entities::db::saml_service_provider::{
    FindSamlServiceProvider, FindSamlServiceProviderByEntityId, SamlServiceProviderEntity,
};
use crate::entities::redis::saml::{
    SAML_DELIVERIES, SAML_REQUESTS, SamlDelivery, SamlInput, SamlRequestState,
};
use crate::services::authorization::request::ErrorPage;
use crate::services::authorization::{
    AuthorizationDescription, DENIED_PAGE, ERROR_PAGE, Next, NextKind, SIGN_IN_PAGE,
};
use crate::services::claims::{
    ClaimSettings, ClaimsService, ClaimsTarget, EMAIL, GROUPS, MemberClaims, PROFILE, ROLES,
};
use crate::services::interaction::{
    Admission, Admit, BrowserSession, InteractionService, SignInDemand,
};
use crate::services::saml_certificate::{
    ActiveSamlCredential, SamlCertificateService, SamlCredential,
};
use crate::services::saml_message::{
    Failure, MAX_INPUT_BYTES, SAML_DELIVER_PATH, SignOn, input_len, peek_issuer,
};
use crate::utils::time::instant_unix_ms;
use crate::utils::token::{
    self, MAX_TOKEN_LEN, SAML_DELIVERY_PREFIX, SAML_REQUEST_PREFIX, TokenHash,
};
use auth::services::authenticate::Authenticator;
use base::Error;
use base::config::{SiteMetadataConfig, WebOrigin};
use base::entities::redis::RedisDb;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::services::access_rule::ResourceAccessService;
use rebac::Caller;
use saml_rs::constants::ParserType;
use std::time::SystemTime;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadOnly, ReadWrite};

/// Runs SAML sign-on requests.
#[derive(Clone)]
pub struct SamlSsoService {
    db: Db<PgSource, ReadOnly>,
    redis: RedisDb<ReadWrite>,
    config: ConfigLoader,
    interaction: InteractionService,
    certificates: SamlCertificateService,
    claims: ClaimsService,
}

impl SamlSsoService {
    pub const fn new(
        db: Db<PgSource, ReadOnly>,
        redis: RedisDb<ReadWrite>,
        config: ConfigLoader,
        authenticator: Authenticator,
        access: ResourceAccessService,
        certificates: SamlCertificateService,
        claims: ClaimsService,
    ) -> Self {
        Self {
            db,
            redis,
            config,
            interaction: InteractionService::new(authenticator, access),
            certificates,
            claims,
        }
    }
}

/// What a SAML endpoint answers the browser with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SamlStep {
    /// Go to this absolute URL: a page of the web frontend.
    Redirect(String),
    /// Carry this message to the service provider.
    Deliver(SamlDelivery),
}

/// A request to `/saml/sso`: the `AuthnRequest` as the browser sent it, and
/// the session token of the browser's session cookie, if any.
pub struct BeginSso {
    pub input: SamlInput,
    pub session_token: Option<String>,
}

/// Go on with request `request` after the member signed in (or chose not
/// to): `caller` is the browser's session, if any. `NotFound` for an
/// unknown or expired request.
pub struct ContinueSso {
    pub request: String,
    pub caller: Option<Caller>,
}

/// What the denied page shows: the application, and no scopes. `NotFound`
/// for an unknown or expired request.
pub struct DescribeSso {
    pub request: String,
}

/// The member gave up on the request: the service provider gets
/// `RequestDenied`. `NotFound` for an unknown or expired request.
pub struct CancelSso {
    pub request: String,
}

/// The message waiting under `id` at `/saml/deliver`, once. Without one,
/// the error page `request_expired`.
pub struct TakeDelivery {
    pub id: String,
}

/// The settings SAML's endpoints read, and the URLs they send browsers to.
pub(crate) struct SamlContext {
    pub(crate) issuer: Issuer,
    web_origin: WebOrigin,
}

impl SamlContext {
    pub(crate) async fn load(config: &ConfigLoader) -> Result<Self, Error> {
        let connection = config
            .process(LoadConfig::<ApplicationConnectionConfig>::new())
            .await?;
        let site = config
            .process(LoadConfig::<SiteMetadataConfig>::new())
            .await?;
        Ok(Self {
            issuer: connection.issuer,
            web_origin: site.web_origin,
        })
    }

    /// The page of the web frontend at `path` for request `id`.
    pub(crate) fn page(&self, path: &str, id: &str) -> String {
        format!("{}{path}?request={id}", self.web_origin.as_str())
    }

    pub(crate) fn error_page(&self, page: ErrorPage) -> String {
        format!(
            "{}{ERROR_PAGE}?error={}",
            self.web_origin.as_str(),
            page.as_str()
        )
    }

    /// Keep `delivery` for the browser to fetch once, and answer where it
    /// fetches it.
    pub(crate) async fn hold(
        &self,
        redis: &RedisDb<ReadWrite>,
        delivery: SamlDelivery,
    ) -> Result<String, Error> {
        let id = token::generate(SAML_DELIVERY_PREFIX);
        redis
            .process(SAML_DELIVERIES.put(&token::hash(&id), delivery))
            .await?;
        Ok(format!(
            "{}?id={id}",
            self.issuer.endpoint(SAML_DELIVER_PATH)
        ))
    }
}

/// Where a request went.
enum Outcome {
    /// It waits, or failed where no response may go: a page of the web
    /// frontend.
    Page(Next),
    /// It is answered: a message for the service provider.
    Deliver(SamlDelivery),
}

/// What a waiting request is resumed for.
enum Resume {
    /// Go on, with the browser's session.
    Continue(Option<Caller>),
    /// Give up.
    Cancel,
}

/// A request as every step needs it.
struct Open<'a> {
    id: &'a str,
    hash: TokenHash,
    state: SamlRequestState,
    provider: SamlServiceProviderEntity,
    sign_on: SignOn,
}

impl SamlSsoService {
    /// The waiting request `id` and its hash; `NotFound` if there is none.
    async fn waiting(&self, id: &str) -> Result<(TokenHash, SamlRequestState), Error> {
        if id.len() > MAX_TOKEN_LEN {
            return Err(Error::NotFound);
        }
        let hash = token::hash(id);
        let state = self
            .redis
            .process(SAML_REQUESTS.get(&hash))
            .await?
            .ok_or(Error::NotFound)?;
        Ok((hash, state))
    }

    /// Read the request in `input` as `provider`'s, and check where it
    /// wants its answer; the error page it gets otherwise.
    fn open(
        context: &SamlContext,
        credential: &SamlCredential,
        provider: &SamlServiceProviderEntity,
        input: &SamlInput,
    ) -> Result<SignOn, ErrorPage> {
        let sign_on = SignOn::open(
            &context.issuer,
            credential,
            provider,
            input,
            SystemTime::now(),
        )
        .map_err(|error| {
            tracing::debug!(%error, "refused a SAML sign-on request");
            ErrorPage::InvalidRequest
        })?;
        sign_on.check_acs(provider)?;
        Ok(sign_on)
    }

    /// Take a request as far as it goes: the member must be signed in as
    /// it needs and admitted by the application's access rule
    /// ([`Admit`]); then the service provider gets its response. A passive
    /// request fails at the service provider instead of showing a page.
    async fn advance(
        &self,
        context: &SamlContext,
        request: Open<'_>,
        caller: Option<Caller>,
    ) -> Result<Outcome, Error> {
        let Open {
            id,
            hash,
            state,
            provider,
            sign_on,
        } = request;
        let application = ApplicationId(state.application_id);
        let admission = self
            .interaction
            .process(Admit {
                application,
                demand: SignInDemand {
                    force: sign_on.force_authn(),
                    max_age_secs: None,
                    since_unix_ms: state.created_at_unix_ms,
                },
                caller,
            })
            .await?;
        let (kind, path, failure) = match admission {
            Admission::SignIn => (NextKind::SignIn, SIGN_IN_PAGE, Failure::NoPassive),
            Admission::Denied => (NextKind::AccessDenied, DENIED_PAGE, Failure::RequestDenied),
            Admission::Admitted { caller, member } => {
                // What OIDC's userinfo endpoint releases for every scope.
                let claims = self
                    .claims
                    .process(MemberClaims {
                        member: MemberId(member),
                        application,
                        scopes: [EMAIL, GROUPS, PROFILE, ROLES].map(str::to_owned).to_vec(),
                        settings: ClaimSettings {
                            groups_claim: GROUPS.to_owned(),
                            roles_claim: ROLES.to_owned(),
                            group_filter: Vec::new(),
                            profile_in_id_token: false,
                        },
                        target: ClaimsTarget::UserInfo,
                    })
                    .await?;
                let delivery = match claims {
                    Some(claims) => {
                        let rows = self
                            .db
                            .process(SamlAttributesOf {
                                application_ids: vec![application.0],
                            })
                            .await?;
                        sign_on.answer(
                            &provider,
                            &rows,
                            member,
                            caller.authenticated_at(),
                            &claims,
                        )?
                    }
                    // No longer active.
                    None => sign_on.fail(Failure::RequestDenied)?,
                };
                self.redis.process(SAML_REQUESTS.remove(&hash)).await?;
                return Ok(Outcome::Deliver(delivery));
            }
        };
        if sign_on.is_passive() {
            self.redis.process(SAML_REQUESTS.remove(&hash)).await?;
            return Ok(Outcome::Deliver(sign_on.fail(failure)?));
        }
        self.redis.process(SAML_REQUESTS.put(&hash, state)).await?;
        Ok(Outcome::Page(Next {
            kind,
            location: context.page(path, id),
        }))
    }

    /// Read the waiting request `id` again and go on with it, or give it
    /// up. A request that can't be read any more (its service provider is
    /// gone, or changed) ends on the error page.
    async fn resume(&self, id: &str, resume: Resume) -> Result<Next, Error> {
        let (hash, state) = self.waiting(id).await?;
        let context = SamlContext::load(&self.config).await?;
        let provider = self
            .db
            .process(FindSamlServiceProvider {
                application_id: ApplicationId(state.application_id),
            })
            .await?;
        let credential = self.certificates.process(ActiveSamlCredential).await?;
        let opened = provider
            .ok_or(ErrorPage::UnknownClient)
            .and_then(|provider| {
                Self::open(&context, &credential, &provider, &state.input)
                    .map(|sign_on| (provider, sign_on))
            });
        let (provider, sign_on) = match opened {
            Ok(opened) => opened,
            Err(page) => {
                self.redis.process(SAML_REQUESTS.remove(&hash)).await?;
                return Ok(Next {
                    kind: NextKind::Error,
                    location: context.error_page(page),
                });
            }
        };
        let outcome = match resume {
            Resume::Continue(caller) => {
                let request = Open {
                    id,
                    hash,
                    state,
                    provider,
                    sign_on,
                };
                self.advance(&context, request, caller).await?
            }
            Resume::Cancel => {
                self.redis.process(SAML_REQUESTS.remove(&hash)).await?;
                Outcome::Deliver(sign_on.fail(Failure::RequestDenied)?)
            }
        };
        match outcome {
            Outcome::Page(next) => Ok(next),
            Outcome::Deliver(delivery) => Ok(Next {
                kind: NextKind::Client,
                location: context.hold(&self.redis, delivery).await?,
            }),
        }
    }
}

impl Processor<BeginSso> for SamlSsoService {
    type Output = SamlStep;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: BeginSso) -> Result<SamlStep, Error> {
        let context = SamlContext::load(&self.config).await?;
        let refused = |page| Ok(SamlStep::Redirect(context.error_page(page)));
        if input_len(&input.input) > MAX_INPUT_BYTES {
            return refused(ErrorPage::InvalidRequest);
        }
        let Some(entity_id) = peek_issuer(&input.input, ParserType::SamlRequest) else {
            return refused(ErrorPage::InvalidRequest);
        };
        let provider = self
            .db
            .process(FindSamlServiceProviderByEntityId { entity_id })
            .await?;
        let Some(provider) = provider else {
            return refused(ErrorPage::UnknownClient);
        };
        let credential = self.certificates.process(ActiveSamlCredential).await?;
        let sign_on = match Self::open(&context, &credential, &provider, &input.input) {
            Ok(sign_on) => sign_on,
            Err(page) => return refused(page),
        };
        let id = token::generate(SAML_REQUEST_PREFIX);
        let request = Open {
            id: &id,
            hash: token::hash(&id),
            state: SamlRequestState {
                application_id: provider.application_id.0,
                input: input.input,
                created_at_unix_ms: instant_unix_ms(SystemTime::now()),
            },
            provider,
            sign_on,
        };
        let caller = self
            .interaction
            .process(BrowserSession {
                session_token: input.session_token,
            })
            .await?;
        Ok(match self.advance(&context, request, caller).await? {
            Outcome::Page(next) => SamlStep::Redirect(next.location),
            Outcome::Deliver(delivery) => SamlStep::Deliver(delivery),
        })
    }
}

impl Processor<ContinueSso> for SamlSsoService {
    type Output = Next;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ContinueSso) -> Result<Next, Error> {
        self.resume(&input.request, Resume::Continue(input.caller))
            .await
    }
}

impl Processor<DescribeSso> for SamlSsoService {
    type Output = AuthorizationDescription;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: DescribeSso) -> Result<AuthorizationDescription, Error> {
        let (_, state) = self.waiting(&input.request).await?;
        let id = ApplicationId(state.application_id);
        let application = self
            .db
            .process(FindApplication { id })
            .await?
            .ok_or(Error::NotFound)?;
        Ok(AuthorizationDescription {
            application_id: id,
            application_name: application.name,
            icon_url: application.icon_url,
            scopes: Vec::new(),
            login_hint: None,
        })
    }
}

impl Processor<CancelSso> for SamlSsoService {
    type Output = Next;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: CancelSso) -> Result<Next, Error> {
        self.resume(&input.request, Resume::Cancel).await
    }
}

impl Processor<TakeDelivery> for SamlSsoService {
    type Output = SamlStep;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: TakeDelivery) -> Result<SamlStep, Error> {
        let found = if input.id.len() > MAX_TOKEN_LEN {
            None
        } else {
            let hash = token::hash(&input.id);
            self.redis
                .process(SAML_DELIVERIES.get(&hash))
                .await?
                .map(|delivery| (hash, delivery))
        };
        let Some((hash, delivery)) = found else {
            let context = SamlContext::load(&self.config).await?;
            return Ok(SamlStep::Redirect(
                context.error_page(ErrorPage::RequestExpired),
            ));
        };
        self.redis.process(SAML_DELIVERIES.remove(&hash)).await?;
        Ok(SamlStep::Deliver(delivery))
    }
}
