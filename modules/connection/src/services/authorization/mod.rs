//! `AuthorizationService`: the OIDC authorization endpoint (code flow with
//! S256 PKCE).
//!
//! `/authorize` checks the request ([`request`]), then [`advance`]s it as
//! far as it goes without the member: sign-in, the application's access
//! rule, consent, and finally an authorization code for the client. Where
//! the member must act, the request waits in Redis under its ID (`azr_…`)
//! and the browser goes to a page of the web frontend (on
//! `SiteMetadataConfig::web_origin`), which answers through the `edge`
//! RPCs and then sends the browser to the [`Next`] location:
//!
//! | Page                          | Shown when                                   |
//! |-------------------------------|----------------------------------------------|
//! | `/oauth/sign-in?request=<id>` | the member must sign in (again)              |
//! | `/oauth/consent?request=<id>` | the member must consent to the scopes        |
//! | `/oauth/denied?request=<id>`  | the access rule does not admit the member    |
//! | `/oauth/error?error=<code>`   | the request can't go back to the client      |
//!
//! The sign-in page passes `/oauth/continue?request=<id>` as the sign-in's
//! `return_to`; that page calls [`ContinueAuthorization`]. Every redirect
//! to the client carries `iss` (RFC 9207).
//!
//! [`advance`]: AuthorizationService::advance

pub mod request;

use crate::config::{ApplicationConnectionConfig, Issuer};
use crate::entities::db::application::{ApplicationEntity, ApplicationId, FindApplication};
use crate::entities::db::consent::{FindConsent, UpsertConsent};
use crate::entities::db::oidc_client::{ConsentPolicy, FindOidcClient, OidcClientEntity};
use crate::entities::redis::authorization::{CodeState, REQUESTS, RequestState};
use crate::services::application_resource;
use crate::services::authorization_code::{AuthorizationCodeService, IssueCode};
use crate::services::now_utc;
use crate::utils::time::instant_unix_ms;
use crate::utils::token::{self, MAX_TOKEN_LEN, REQUEST_PREFIX, TokenHash};
use auth::services::authenticate::{Authenticate, AuthenticateError, Authenticator};
use auth::utils::method;
use base::Error;
use base::config::{SiteMetadataConfig, WebOrigin};
use base::entities::redis::RedisDb;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::services::access_rule::{AccessDecision, CheckAccess, ResourceAccessService};
use rebac::{Caller, Subject};
use request::{
    ClientError, ErrorPage, SessionFacts, client_id, client_redirect, echoed_state, merge_scopes,
    needs_consent, needs_sign_in, parse_params, registered_redirect_uri, validate,
};
use std::time::SystemTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};

/// The sign-in page.
pub const SIGN_IN_PAGE: &str = "/oauth/sign-in";
/// The consent page.
pub const CONSENT_PAGE: &str = "/oauth/consent";
/// The page that tells the member the application does not admit them.
pub const DENIED_PAGE: &str = "/oauth/denied";
/// The error page, for requests that can't go back to the client.
pub const ERROR_PAGE: &str = "/oauth/error";
/// Where the sign-in page returns to; it calls [`ContinueAuthorization`].
pub const CONTINUE_PAGE: &str = "/oauth/continue";

/// What the browser is sent to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextKind {
    /// Back to the client, with a code or an error.
    Client,
    SignIn,
    Consent,
    AccessDenied,
    /// The error page.
    Error,
}

/// Where the browser goes next: an absolute URL, the client's redirect URI
/// or a page of the web frontend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Next {
    pub kind: NextKind,
    pub location: String,
}

/// Runs authorization requests.
#[derive(Clone)]
pub struct AuthorizationService {
    db: Db<PgSource, ReadWrite>,
    redis: RedisDb<ReadWrite>,
    config: ConfigLoader,
    authenticator: Authenticator,
    access: ResourceAccessService,
    codes: AuthorizationCodeService,
}

impl AuthorizationService {
    pub const fn new(
        db: Db<PgSource, ReadWrite>,
        redis: RedisDb<ReadWrite>,
        config: ConfigLoader,
        authenticator: Authenticator,
        access: ResourceAccessService,
        codes: AuthorizationCodeService,
    ) -> Self {
        Self {
            db,
            redis,
            config,
            authenticator,
            access,
            codes,
        }
    }
}

/// A request to `/authorize`: its query or form parameters, and the session
/// token of the browser's session cookie, if any.
pub struct BeginAuthorization {
    pub params: Vec<(String, String)>,
    pub session_token: Option<String>,
}

/// Go on with request `request` after the member signed in (or chose not
/// to): `caller` is the browser's session, if any. `NotFound` for an
/// unknown or expired request.
pub struct ContinueAuthorization {
    pub request: String,
    pub caller: Option<Caller>,
}

/// What the consent page shows. `NotFound` for an unknown or expired
/// request.
pub struct DescribeAuthorization {
    pub request: String,
}

/// What a waiting request asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizationDescription {
    pub application_id: ApplicationId,
    pub application_name: String,
    pub icon_url: Option<String>,
    /// Sorted.
    pub scopes: Vec<String>,
    pub login_hint: Option<String>,
}

/// The member's answer on the consent page. `NotFound` for an unknown or
/// expired request.
pub struct AnswerConsent {
    pub request: String,
    pub caller: Caller,
    pub approve: bool,
}

/// The member gave up on the request: the client gets `access_denied`.
/// `NotFound` for an unknown or expired request.
pub struct CancelAuthorization {
    pub request: String,
}

/// The settings every step reads.
struct Context {
    issuer: Issuer,
    web_origin: WebOrigin,
}

impl Context {
    /// The page at `path` for request `id`.
    fn page(&self, kind: NextKind, path: &str, id: &str) -> Next {
        Next {
            kind,
            location: format!("{}{path}?request={id}", self.web_origin.as_str()),
        }
    }

    fn error_page(&self, page: ErrorPage) -> Next {
        Next {
            kind: NextKind::Error,
            location: format!(
                "{}{ERROR_PAGE}?error={}",
                self.web_origin.as_str(),
                page.as_str()
            ),
        }
    }

    /// Back to the client with `error`, echoing `state`.
    fn client_error(
        &self,
        redirect_uri: &str,
        error: ClientError,
        state: Option<&str>,
    ) -> Result<Next, Error> {
        let mut pairs = vec![
            ("error", error.error),
            ("error_description", error.description),
        ];
        if let Some(state) = state {
            pairs.push(("state", state));
        }
        pairs.push(("iss", self.issuer.as_str()));
        Ok(Next {
            kind: NextKind::Client,
            location: client_redirect(redirect_uri, &pairs)?,
        })
    }
}

/// Where [`AuthorizationService::gate`] left a request.
enum Gate {
    /// It went somewhere already.
    Done(Next),
    /// The member is signed in and admitted.
    Admitted {
        client: Box<OidcClientEntity>,
        caller: Caller,
        member: Uuid,
    },
}

/// The member a caller is; `None` for a service account.
fn member_of(caller: &Caller) -> Option<Uuid> {
    match caller.subject() {
        Subject::Member(id) => Some(id),
        Subject::ServiceAccount(_) => None,
    }
}

impl AuthorizationService {
    async fn context(&self) -> Result<Context, Error> {
        let connection = self
            .config
            .process(LoadConfig::<ApplicationConnectionConfig>::new())
            .await?;
        let site = self
            .config
            .process(LoadConfig::<SiteMetadataConfig>::new())
            .await?;
        Ok(Context {
            issuer: connection.issuer,
            web_origin: site.web_origin,
        })
    }

    /// The application `id` and its OIDC client, if both exist.
    async fn client(
        &self,
        id: ApplicationId,
    ) -> Result<Option<(ApplicationEntity, OidcClientEntity)>, Error> {
        let Some(application) = self.db.process(FindApplication { id }).await? else {
            return Ok(None);
        };
        let client = self
            .db
            .process(FindOidcClient { application_id: id })
            .await?;
        Ok(client.map(|client| (application, client)))
    }

    /// The member behind `session_token`, if it authenticates one.
    async fn session(&self, session_token: Option<String>) -> Result<Option<Caller>, Error> {
        let Some(bearer) = session_token else {
            return Ok(None);
        };
        match self.authenticator.process(Authenticate { bearer }).await {
            Ok(caller) => Ok(member_of(&caller).is_some().then_some(caller)),
            Err(AuthenticateError::Rejected(_)) => Ok(None),
            Err(AuthenticateError::Internal(error)) => Err(error),
        }
    }

    /// The waiting request `id` and its hash; `NotFound` if there is none.
    async fn waiting(&self, id: &str) -> Result<(TokenHash, RequestState), Error> {
        if id.len() > MAX_TOKEN_LEN {
            return Err(Error::NotFound);
        }
        let hash = token::hash(id);
        let request = self
            .redis
            .process(REQUESTS.get(&hash))
            .await?
            .ok_or(Error::NotFound)?;
        Ok((hash, request))
    }

    /// Keep `request` waiting under `hash` and show the page at `path`.
    async fn wait(
        &self,
        context: &Context,
        id: &str,
        hash: &TokenHash,
        request: RequestState,
        kind: NextKind,
        path: &str,
    ) -> Result<Next, Error> {
        self.redis.process(REQUESTS.put(hash, request)).await?;
        Ok(context.page(kind, path, id))
    }

    /// End `request` and send the client `error` with `description`.
    async fn finish(
        &self,
        context: &Context,
        hash: &TokenHash,
        request: &RequestState,
        error: &'static str,
        description: &'static str,
    ) -> Result<Next, Error> {
        self.redis.process(REQUESTS.remove(hash)).await?;
        context.client_error(
            &request.redirect_uri,
            ClientError { error, description },
            request.state.as_deref(),
        )
    }

    /// Steps 1–3 of [`advance`](Self::advance): the client still exists,
    /// the member is signed in as the request needs, and the access rule
    /// admits them.
    async fn gate(
        &self,
        context: &Context,
        id: &str,
        hash: &TokenHash,
        request: &RequestState,
        caller: Option<Caller>,
    ) -> Result<Gate, Error> {
        let Some((_, client)) = self.client(ApplicationId(request.application_id)).await? else {
            self.redis.process(REQUESTS.remove(hash)).await?;
            return Ok(Gate::Done(context.error_page(ErrorPage::UnknownClient)));
        };
        let caller = caller.filter(|caller| member_of(caller).is_some());
        let facts = caller.as_ref().and_then(|caller| {
            Some(SessionFacts {
                member: member_of(caller)?,
                session: caller.credential(),
                authenticated_at_ms: instant_unix_ms(caller.authenticated_at()),
                methods: caller.methods().to_vec(),
            })
        });
        let now_ms = instant_unix_ms(SystemTime::now());
        let (Some(caller), Some(facts)) = (caller, facts) else {
            return self
                .sign_in(context, id, hash, request)
                .await
                .map(Gate::Done);
        };
        if needs_sign_in(Some(&facts), request, now_ms) {
            return self
                .sign_in(context, id, hash, request)
                .await
                .map(Gate::Done);
        }
        let decision = self
            .access
            .process(CheckAccess {
                member: MemberId(facts.member),
                resource: application_resource(ApplicationId(request.application_id)),
            })
            .await?;
        if let AccessDecision::Deny(_) = decision {
            let next = if request.prompt_none {
                self.finish(
                    context,
                    hash,
                    request,
                    "access_denied",
                    "the member may not use this application",
                )
                .await?
            } else {
                self.wait(
                    context,
                    id,
                    hash,
                    request.clone(),
                    NextKind::AccessDenied,
                    DENIED_PAGE,
                )
                .await?
            };
            return Ok(Gate::Done(next));
        }
        Ok(Gate::Admitted {
            client: Box::new(client),
            caller,
            member: facts.member,
        })
    }

    /// The member must sign in: fail at the client for `prompt=none`, else
    /// show the sign-in page.
    async fn sign_in(
        &self,
        context: &Context,
        id: &str,
        hash: &TokenHash,
        request: &RequestState,
    ) -> Result<Next, Error> {
        if request.prompt_none {
            self.finish(
                context,
                hash,
                request,
                "login_required",
                "the member must sign in",
            )
            .await
        } else {
            self.wait(
                context,
                id,
                hash,
                request.clone(),
                NextKind::SignIn,
                SIGN_IN_PAGE,
            )
            .await
        }
    }

    /// Take `request` as far as it goes:
    ///
    /// 1. the application and its client must still exist;
    /// 2. the member must be signed in as the request needs
    ///    ([`needs_sign_in`]);
    /// 3. the access rule must admit them;
    /// 4. they must have consented ([`needs_consent`]);
    /// 5. then the client gets a code.
    ///
    /// With `prompt=none` a step that needs the member fails at the client
    /// (`login_required`, `access_denied`, `consent_required`) instead of
    /// showing a page.
    async fn advance(
        &self,
        context: &Context,
        id: &str,
        hash: TokenHash,
        request: RequestState,
        caller: Option<Caller>,
    ) -> Result<Next, Error> {
        let (client, caller, member) = match self.gate(context, id, &hash, &request, caller).await?
        {
            Gate::Done(next) => return Ok(next),
            Gate::Admitted {
                client,
                caller,
                member,
            } => (client, caller, member),
        };
        let recorded = self
            .db
            .process(FindConsent {
                member_id: MemberId(member),
                application_id: client.application_id,
            })
            .await?;
        let recorded = recorded.as_ref().map(|consent| consent.scopes.as_slice());
        if needs_consent(client.consent_policy, &request, member, recorded) {
            return if request.prompt_none {
                self.finish(
                    context,
                    &hash,
                    &request,
                    "consent_required",
                    "the member must consent",
                )
                .await
            } else {
                self.wait(context, id, &hash, request, NextKind::Consent, CONSENT_PAGE)
                    .await
            };
        }
        self.issue(context, &hash, request, &caller, member).await
    }

    /// End `request` with a code for the client.
    async fn issue(
        &self,
        context: &Context,
        hash: &TokenHash,
        request: RequestState,
        caller: &Caller,
        member: Uuid,
    ) -> Result<Next, Error> {
        let RequestState {
            application_id,
            redirect_uri,
            scopes,
            state,
            nonce,
            code_challenge,
            ..
        } = request;
        let code = self
            .codes
            .process(IssueCode {
                grant: CodeState {
                    grant_id: Uuid::now_v7(),
                    application_id,
                    redirect_uri: redirect_uri.clone(),
                    code_challenge,
                    scopes,
                    nonce,
                    member_id: member,
                    session_id: caller.credential(),
                    auth_time_unix_ms: instant_unix_ms(caller.authenticated_at()),
                    auth_methods: caller
                        .methods()
                        .iter()
                        .map(|method| method::name(*method).to_owned())
                        .collect(),
                },
            })
            .await?;
        self.redis.process(REQUESTS.remove(hash)).await?;
        let mut pairs = vec![("code", code.as_str())];
        if let Some(state) = state.as_deref() {
            pairs.push(("state", state));
        }
        pairs.push(("iss", context.issuer.as_str()));
        Ok(Next {
            kind: NextKind::Client,
            location: client_redirect(&redirect_uri, &pairs)?,
        })
    }
}

impl Processor<BeginAuthorization> for AuthorizationService {
    type Output = Next;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: BeginAuthorization) -> Result<Next, Error> {
        let params = parse_params(input.params);
        let context = self.context().await?;
        let application = match client_id(&params) {
            Ok(application) => application,
            Err(page) => return Ok(context.error_page(page)),
        };
        let Some((_, client)) = self.client(application).await? else {
            return Ok(context.error_page(ErrorPage::UnknownClient));
        };
        let redirect_uri = match registered_redirect_uri(&params, &client) {
            Ok(uri) => uri,
            Err(page) => return Ok(context.error_page(page)),
        };
        let valid = match validate(&params, &client) {
            Ok(valid) => valid,
            Err(error) => {
                return context.client_error(redirect_uri, error, echoed_state(&params));
            }
        };
        let id = token::generate(REQUEST_PREFIX);
        let request = valid.into_state(application, instant_unix_ms(SystemTime::now()));
        let caller = self.session(input.session_token).await?;
        self.advance(&context, &id, token::hash(&id), request, caller)
            .await
    }
}

impl Processor<ContinueAuthorization> for AuthorizationService {
    type Output = Next;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ContinueAuthorization) -> Result<Next, Error> {
        let (hash, request) = self.waiting(&input.request).await?;
        let context = self.context().await?;
        self.advance(&context, &input.request, hash, request, input.caller)
            .await
    }
}

impl Processor<DescribeAuthorization> for AuthorizationService {
    type Output = AuthorizationDescription;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(
        &self,
        input: DescribeAuthorization,
    ) -> Result<AuthorizationDescription, Error> {
        let (_, request) = self.waiting(&input.request).await?;
        let id = ApplicationId(request.application_id);
        let application = self
            .db
            .process(FindApplication { id })
            .await?
            .ok_or(Error::NotFound)?;
        Ok(AuthorizationDescription {
            application_id: id,
            application_name: application.name,
            icon_url: application.icon_url,
            scopes: request.scopes,
            login_hint: request.login_hint,
        })
    }
}

impl Processor<AnswerConsent> for AuthorizationService {
    type Output = Next;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: AnswerConsent) -> Result<Next, Error> {
        let (hash, mut request) = self.waiting(&input.request).await?;
        let context = self.context().await?;
        let (client, caller, member) = match self
            .gate(
                &context,
                &input.request,
                &hash,
                &request,
                Some(input.caller),
            )
            .await?
        {
            Gate::Done(next) => return Ok(next),
            Gate::Admitted {
                client,
                caller,
                member,
            } => (client, caller, member),
        };
        if !input.approve {
            return self
                .finish(
                    &context,
                    &hash,
                    &request,
                    "access_denied",
                    "the member declined",
                )
                .await;
        }
        if client.consent_policy == ConsentPolicy::Explicit {
            let member_id = MemberId(member);
            let recorded = self
                .db
                .process(FindConsent {
                    member_id,
                    application_id: client.application_id,
                })
                .await?;
            let scopes = merge_scopes(
                recorded
                    .as_ref()
                    .map_or(&[], |consent| consent.scopes.as_slice()),
                &request.scopes,
            );
            self.db
                .process(UpsertConsent {
                    member_id,
                    application_id: client.application_id,
                    scopes,
                    now: now_utc()?,
                })
                .await?;
        }
        request.consented_by = Some(member);
        self.issue(&context, &hash, request, &caller, member).await
    }
}

impl Processor<CancelAuthorization> for AuthorizationService {
    type Output = Next;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: CancelAuthorization) -> Result<Next, Error> {
        let (hash, request) = self.waiting(&input.request).await?;
        let context = self.context().await?;
        self.finish(
            &context,
            &hash,
            &request,
            "access_denied",
            "the request was cancelled",
        )
        .await
    }
}
