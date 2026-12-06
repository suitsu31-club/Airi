//! `LogoutService`: RP-initiated logout (OpenID Connect RP-Initiated Logout
//! 1.0) at the end-session endpoint.
//!
//! A client sends the browser to `/end_session`, usually with the ID token
//! it holds as `id_token_hint`. When the hint names the browser's session,
//! the session ends at once; otherwise the request waits in Redis under its
//! ID (`lgr_…`) and the browser goes to the web frontend's sign-out page,
//! which asks the member through the `edge` RPCs ([`DescribeLogout`],
//! [`AnswerLogout`]). Either way the browser then goes to the client's
//! registered `post_logout_redirect_uri` (with `state`), or to the sign-in
//! page when the request names none. Ending the session ends its token
//! grants and sends the back-channel logout tokens
//! ([`backchannel`](crate::services::backchannel)).
//!
//! | Page                          | Shown when                                   |
//! |-------------------------------|----------------------------------------------|
//! | `/oauth/sign-out?request=<id>`| the member must confirm signing out          |
//! | `/oauth/error?error=<code>`   | the request can't go back to the client      |

use crate::config::{ApplicationConnectionConfig, Issuer};
use crate::entities::db::application::{ApplicationId, FindApplication};
use crate::entities::db::oidc_client::{FindOidcClient, OidcClientEntity};
use crate::entities::redis::logout::{LOGOUT_REQUESTS, LogoutRequestState};
use crate::services::authorization::ERROR_PAGE;
use crate::services::authorization::request::{ErrorPage, client_redirect, parse_params};
use crate::services::signing_key::{SigningKeyService, VerificationKeys};
use crate::utils::jwt::verify_rs256;
use crate::utils::token::{self, LOGOUT_REQUEST_PREFIX, MAX_TOKEN_LEN, TokenHash};
use auth::services::authenticate::{Authenticate, AuthenticateError, Authenticator};
use auth::services::session::{EndCallerSession, SessionService};
use base::Error;
use base::config::{SiteMetadataConfig, WebOrigin};
use base::entities::redis::RedisDb;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use rebac::{Caller, Subject};
use serde_json::{Map, Value};
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};

/// The sign-out confirmation page.
pub const SIGN_OUT_PAGE: &str = "/oauth/sign-out";
/// Where the browser lands without a client to return to: the web
/// frontend's sign-in page.
pub const SIGNED_OUT_PAGE: &str = "/sign-in";

/// The longest `state` kept, in bytes.
const MAX_STATE_LEN: usize = 2048;

/// Runs logout requests.
#[derive(Clone)]
pub struct LogoutService {
    db: Db<PgSource, ReadWrite>,
    redis: RedisDb<ReadWrite>,
    config: ConfigLoader,
    keys: SigningKeyService,
    authenticator: Authenticator,
    sessions: SessionService,
}

impl LogoutService {
    pub const fn new(
        db: Db<PgSource, ReadWrite>,
        redis: RedisDb<ReadWrite>,
        config: ConfigLoader,
        keys: SigningKeyService,
        authenticator: Authenticator,
        sessions: SessionService,
    ) -> Self {
        Self {
            db,
            redis,
            config,
            keys,
            authenticator,
            sessions,
        }
    }
}

/// What a verified ID token hint says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hint {
    /// The client it was issued to (`aud`).
    pub client: ApplicationId,
    /// The member it is about (`sub`).
    pub member: Uuid,
    /// The session it was issued in (`sid`), if it says.
    pub session: Option<Uuid>,
}

/// The claim `name` of `claims` as a UUID; `None` when absent, not a
/// string or not a UUID.
fn uuid_claim(claims: &Map<String, Value>, name: &str) -> Option<Uuid> {
    Uuid::parse_str(claims.get(name)?.as_str()?).ok()
}

/// What the verified claims of an ID token `issuer` signed say; `None` when
/// another issuer signed it, `aud` or `sub` is not a UUID, or `sid` is
/// present but not a UUID. `exp` is not checked: an expired ID token is
/// still a hint (RP-Initiated Logout 1.0 §2).
pub fn hint_of(claims: &Map<String, Value>, issuer: &Issuer) -> Option<Hint> {
    if claims.get("iss")?.as_str()? != issuer.as_str() {
        return None;
    }
    let session = match claims.get("sid") {
        None => None,
        Some(_) => Some(uuid_claim(claims, "sid")?),
    };
    Some(Hint {
        client: ApplicationId(uuid_claim(claims, "aud")?),
        member: uuid_claim(claims, "sub")?,
        session,
    })
}

/// A request to `/end_session`: its query or form parameters, and the
/// session token of the browser's session cookie, if any. Answers where the
/// browser goes next, as an absolute URL.
pub struct BeginLogout {
    pub params: Vec<(String, String)>,
    pub session_token: Option<String>,
}

/// What the sign-out page shows. `NotFound` for an unknown, expired or
/// answered request.
pub struct DescribeLogout {
    pub request: String,
}

/// The client that asks the member to sign out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogoutApplication {
    pub id: ApplicationId,
    pub name: String,
    pub icon_url: Option<String>,
}

/// What a waiting logout request is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogoutDescription {
    /// `None` when the request named no client, or it was deleted.
    pub application: Option<LogoutApplication>,
}

/// The member's answer on the sign-out page: confirming ends the session
/// the request was made in when `caller` is that session. Answers where the
/// browser goes next either way. `NotFound` for an unknown, expired or
/// answered request.
pub struct AnswerLogout {
    pub request: String,
    pub caller: Option<Caller>,
    pub confirm: bool,
}

/// The settings a request reads.
struct Context {
    issuer: Issuer,
    web_origin: WebOrigin,
}

impl Context {
    fn error_page(&self, page: ErrorPage) -> String {
        format!(
            "{}{ERROR_PAGE}?error={}",
            self.web_origin.as_str(),
            page.as_str()
        )
    }
}

impl LogoutService {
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

    /// What `id_token_hint` says, when it is an ID token this provider
    /// signed with a key it still holds.
    async fn hint(&self, id_token_hint: &str, issuer: &Issuer) -> Result<Option<Hint>, Error> {
        let keys = self.keys.process(VerificationKeys).await?;
        let claims = verify_rs256(id_token_hint, |kid| {
            keys.iter()
                .find(|key| key.id == kid)
                .map(|key| key.private_key.as_slice())
        });
        Ok(claims.and_then(|claims| hint_of(&claims, issuer)))
    }

    /// The member's session behind `session_token`, if it authenticates
    /// one.
    async fn session(&self, session_token: Option<String>) -> Result<Option<Caller>, Error> {
        let Some(bearer) = session_token else {
            return Ok(None);
        };
        match self.authenticator.process(Authenticate { bearer }).await {
            Ok(caller) => Ok(matches!(caller.subject(), Subject::Member(_)).then_some(caller)),
            Err(AuthenticateError::Rejected(_)) => Ok(None),
            Err(AuthenticateError::Internal(error)) => Err(error),
        }
    }

    /// The waiting request `id` and its hash; `NotFound` if there is none.
    async fn waiting(&self, id: &str) -> Result<(TokenHash, LogoutRequestState), Error> {
        if id.len() > MAX_TOKEN_LEN {
            return Err(Error::NotFound);
        }
        let hash = token::hash(id);
        let request = self
            .redis
            .process(LOGOUT_REQUESTS.get(&hash))
            .await?
            .ok_or(Error::NotFound)?;
        Ok((hash, request))
    }

    /// The client of a request: the hint's, or `client_id`'s.
    async fn client(
        &self,
        hint: Option<&Hint>,
        client_id: Option<&str>,
    ) -> Result<Result<Option<OidcClientEntity>, ErrorPage>, Error> {
        let named = match client_id.map(Uuid::parse_str) {
            None => None,
            Some(Ok(id)) => Some(ApplicationId(id)),
            Some(Err(_)) => return Ok(Err(ErrorPage::UnknownClient)),
        };
        let application = match (hint.map(|hint| hint.client), named) {
            (Some(hinted), Some(named)) if hinted != named => {
                return Ok(Err(ErrorPage::InvalidRequest));
            }
            (Some(id), _) | (None, Some(id)) => id,
            (None, None) => return Ok(Ok(None)),
        };
        let client = self
            .db
            .process(FindOidcClient {
                application_id: application,
            })
            .await?;
        Ok(client.map(Some).ok_or(ErrorPage::UnknownClient))
    }
}

/// Where the browser goes once the request is answered: the registered
/// `post_logout_redirect_uri` with `state`, or the sign-in page.
fn done_location(
    context: &Context,
    client: Option<&OidcClientEntity>,
    post_logout_redirect_uri: Option<&str>,
    state: Option<&str>,
) -> Result<Result<String, ErrorPage>, Error> {
    let Some(uri) = post_logout_redirect_uri else {
        return Ok(Ok(format!(
            "{}{SIGNED_OUT_PAGE}",
            context.web_origin.as_str()
        )));
    };
    let registered = client.is_some_and(|client| {
        client
            .post_logout_redirect_uris
            .iter()
            .any(|registered| registered == uri)
    });
    if !registered {
        return Ok(Err(ErrorPage::InvalidPostLogoutRedirectUri));
    }
    Ok(Ok(match state {
        Some(state) => client_redirect(uri, &[("state", state)])?,
        None => uri.to_owned(),
    }))
}

impl Processor<BeginLogout> for LogoutService {
    type Output = String;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: BeginLogout) -> Result<String, Error> {
        let context = self.context().await?;
        let params = parse_params(input.params);
        let state = params.single("state");
        if params.has_repeats() || state.is_some_and(|state| state.len() > MAX_STATE_LEN) {
            return Ok(context.error_page(ErrorPage::InvalidRequest));
        }
        let hint = match params.single("id_token_hint") {
            Some(text) => self.hint(text, &context.issuer).await?,
            None => None,
        };
        let client = match self
            .client(hint.as_ref(), params.single("client_id"))
            .await?
        {
            Ok(client) => client,
            Err(page) => return Ok(context.error_page(page)),
        };
        let done = match done_location(
            &context,
            client.as_ref(),
            params.single("post_logout_redirect_uri"),
            state,
        )? {
            Ok(done) => done,
            Err(page) => return Ok(context.error_page(page)),
        };
        let Some(caller) = self.session(input.session_token).await? else {
            return Ok(done);
        };
        let hinted_session = hint.is_some_and(|hint| {
            caller.subject() == Subject::Member(hint.member)
                && hint.session == Some(caller.credential())
        });
        if hinted_session {
            self.sessions.process(EndCallerSession { caller }).await?;
            return Ok(done);
        }
        let id = token::generate(LOGOUT_REQUEST_PREFIX);
        self.redis
            .process(LOGOUT_REQUESTS.put(
                &token::hash(&id),
                LogoutRequestState {
                    session_id: caller.credential(),
                    application_id: client.map(|client| client.application_id.0),
                    location: done,
                },
            ))
            .await?;
        Ok(format!(
            "{}{SIGN_OUT_PAGE}?request={id}",
            context.web_origin.as_str()
        ))
    }
}

impl Processor<DescribeLogout> for LogoutService {
    type Output = LogoutDescription;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: DescribeLogout) -> Result<LogoutDescription, Error> {
        let (_, request) = self.waiting(&input.request).await?;
        let application = match request.application_id {
            Some(id) => {
                let id = ApplicationId(id);
                self.db
                    .process(FindApplication { id })
                    .await?
                    .map(|application| LogoutApplication {
                        id,
                        name: application.name,
                        icon_url: application.icon_url,
                    })
            }
            None => None,
        };
        Ok(LogoutDescription { application })
    }
}

impl Processor<AnswerLogout> for LogoutService {
    type Output = String;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: AnswerLogout) -> Result<String, Error> {
        let (hash, request) = self.waiting(&input.request).await?;
        self.redis.process(LOGOUT_REQUESTS.remove(&hash)).await?;
        if input.confirm
            && let Some(caller) = input.caller
            && caller.credential() == request.session_id
        {
            self.sessions.process(EndCallerSession { caller }).await?;
        }
        // A declined sign-out still goes back: the client has already ended
        // its own session.
        Ok(request.location)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn issuer() -> Issuer {
        Issuer::try_from("https://id.example.com".to_owned()).unwrap()
    }

    fn claims(value: Value) -> Map<String, Value> {
        let Value::Object(claims) = value else {
            unreachable!()
        };
        claims
    }

    #[test]
    fn an_expired_hint_of_this_issuer_is_read() {
        let client = Uuid::now_v7();
        let member = Uuid::now_v7();
        let session = Uuid::now_v7();
        let hint = hint_of(
            &claims(json!({
                "iss": "https://id.example.com",
                "aud": client.to_string(),
                "sub": member.to_string(),
                "sid": session.to_string(),
                "exp": 1,
            })),
            &issuer(),
        );
        assert_eq!(
            hint,
            Some(Hint {
                client: ApplicationId(client),
                member,
                session: Some(session),
            })
        );
    }

    #[test]
    fn a_hint_of_another_issuer_or_with_a_bad_sid_is_refused() {
        let base = json!({
            "iss": "https://other.example.com",
            "aud": Uuid::now_v7().to_string(),
            "sub": Uuid::now_v7().to_string(),
        });
        assert_eq!(hint_of(&claims(base.clone()), &issuer()), None);
        let mut bad_sid = base;
        bad_sid["iss"] = json!("https://id.example.com");
        bad_sid["sid"] = json!("not-a-uuid");
        assert_eq!(hint_of(&claims(bad_sid), &issuer()), None);
    }
}
