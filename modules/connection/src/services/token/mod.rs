//! `TokenService`: the OAuth 2.0 token endpoint (RFC 6749 §3.2), token
//! revocation (RFC 7009), introspection (RFC 7662) and the OIDC userinfo
//! endpoint (OpenID Connect Core §5.3).
//!
//! Access tokens (`act_…`) and refresh tokens (`rft_…`) are opaque; only
//! their hashes are stored, under a grant (`connection.token_grant`):
//!
//! - `authorization_code` (with the PKCE verifier, unless the client is
//!   exempt and its code has no challenge) redeems a code for an access
//!   token, an ID token, and a refresh token when `offline_access` was
//!   granted. The grant is bound to the member's session: ending it deletes it
//!   (`ON DELETE CASCADE`), and every exchange checks that the session is
//!   live and the application still admits the member. A reused code
//!   revokes the grant it issued (RFC 6749 §4.1.2).
//! - `refresh_token` rotates the refresh token on every use; presenting a
//!   used one revokes the whole grant.
//! - `client_credentials` gives a service account an access token for the
//!   application its `resource` parameter (RFC 8707) names, whose access
//!   rule must admit it through a group or a role.
//!
//! Only a token's audience application may introspect it, with its client
//! secret. Errors follow RFC 6749 §5.2 ([`TokenError`]).

pub mod claims;
pub mod client_auth;
mod flows;
mod userinfo;

use crate::config::ApplicationConnectionConfig;
use crate::entities::db::application::{ApplicationId, FindApplication};
use crate::entities::db::oidc_client::{ClientType, FindOidcClient, OidcClientEntity};
use crate::entities::db::token::{
    AccessTokenEntity, DeleteAccessToken, DeleteExpiredTokenGrants, DeleteTokenGrant,
    FindAccessToken, FindRefreshToken, FindTokenGrant, RefreshTokenEntity, TokenGrantEntity,
    TokenGrantId,
};
use crate::services::authorization::request::{Params, parse_params};
use crate::services::authorization_code::{AuthorizationCodeService, RedeemCode, RedeemError};
use crate::services::claims::{ClaimSettings, ClaimsService, ClaimsTarget, MemberClaims};
use crate::services::client_secret::{ClientSecretService, VerifyClientSecret};
use crate::services::signing_key::{ActiveSigningKey, SigningKeyService};
use crate::services::{application_resource, now_utc};
use crate::utils::jwt::{JWT_TYPE, sign_rs256};
use crate::utils::time::{from_unix_ms, utc};
use crate::utils::token::{
    self, ACCESS_TOKEN_PREFIX, MAX_TOKEN_LEN, REFRESH_TOKEN_PREFIX, TokenHash,
};
use anyhow::anyhow;
use auth::services::authenticate::{Authenticate, AuthenticateError, Authenticator};
use auth::services::session::{KeepSessionAlive, SessionService};
use auth::utils::token::SERVICE_SECRET_PREFIX;
use base::Error;
use base::services::config::{ConfigLoader, LoadConfig};
use claims::{IdTokenClaims, amr, parse_scope, unix_secs};
use client_auth::{ClientCredentials, client_credentials};
use flows::{Issue, Rotation, RotationOutcome};
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::entities::db::service_account::ServiceAccountId;
use membership::services::access_rule::{
    AccessDecision, CheckAccess, CheckServiceAccountAccess, ResourceAccessService,
};
use rebac::Subject;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};

pub use userinfo::{GetUserInfo, UserInfoError};

/// How long a service account's access token lives, at most; also capped
/// by `ApplicationConnectionConfig::max_token_lifetime_secs`.
const SERVICE_ACCOUNT_TOKEN_LIFETIME_SECS: u32 = 3600;
/// The scope that asks for a refresh token.
const OFFLINE_ACCESS: &str = "offline_access";
/// The scope that asks for an ID token.
const OPENID: &str = "openid";

/// Issues, revokes and introspects tokens.
#[derive(Clone)]
pub struct TokenService {
    db: Db<PgSource, ReadWrite>,
    config: ConfigLoader,
    secrets: ClientSecretService,
    codes: AuthorizationCodeService,
    keys: SigningKeyService,
    authenticator: Authenticator,
    sessions: SessionService,
    access: ResourceAccessService,
    claims: ClaimsService,
}

impl TokenService {
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        db: Db<PgSource, ReadWrite>,
        config: ConfigLoader,
        secrets: ClientSecretService,
        codes: AuthorizationCodeService,
        keys: SigningKeyService,
        authenticator: Authenticator,
        sessions: SessionService,
        access: ResourceAccessService,
        claims: ClaimsService,
    ) -> Self {
        Self {
            db,
            config,
            secrets,
            codes,
            keys,
            authenticator,
            sessions,
            access,
            claims,
        }
    }
}

/// A request to the token endpoint: its form parameters and its
/// `Authorization` header, if any.
pub struct ExchangeToken {
    pub params: Vec<(String, String)>,
    pub authorization: Option<String>,
}

/// A request to the revocation endpoint, likewise. Revoking a token that
/// is unknown, expired or already revoked succeeds.
pub struct RevokeToken {
    pub params: Vec<(String, String)>,
    pub authorization: Option<String>,
}

/// A request to the introspection endpoint, likewise.
pub struct IntrospectToken {
    pub params: Vec<(String, String)>,
    pub authorization: Option<String>,
}

/// Delete every grant whose tokens all expired by `now`. Unguarded: for
/// the cleanup job. Answers how many.
pub struct ExpireTokenGrants {
    pub now: PrimitiveDateTime,
}

/// What the token endpoint issued. The values are shown only here.
#[derive(Debug)]
pub struct IssuedTokens {
    pub access_token: String,
    pub expires_in: u32,
    pub id_token: Option<String>,
    pub refresh_token: Option<String>,
    /// The access token's scopes; empty for a service account.
    pub scopes: Vec<String>,
}

/// What introspecting a token found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Introspection {
    /// Unknown, expired, revoked, another application's, or its holder is
    /// no longer admitted.
    Inactive,
    Active(ActiveToken),
}

/// An access token that is active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveToken {
    pub scopes: Vec<String>,
    /// The application that redeemed the code, or the service account.
    pub client_id: Uuid,
    /// The member or the service account.
    pub subject: Uuid,
    pub audience: ApplicationId,
    pub issuer: String,
    /// Unix seconds.
    pub issued_at: i64,
    /// Unix seconds.
    pub expires_at: i64,
}

/// Why a request failed (RFC 6749 §5.2, RFC 7009 §2.2.1, RFC 8707 §2).
#[derive(Debug, thiserror::Error)]
pub enum TokenError {
    #[error("invalid_request: {0}")]
    InvalidRequest(&'static str),
    /// Client authentication failed; `basic` when the client sent the
    /// `Authorization` header, which the answer then challenges.
    #[error("invalid_client")]
    InvalidClient { basic: bool },
    #[error("invalid_grant: {0}")]
    InvalidGrant(&'static str),
    #[error("unauthorized_client: {0}")]
    UnauthorizedClient(&'static str),
    #[error("unsupported_grant_type")]
    UnsupportedGrantType,
    #[error("invalid_scope: {0}")]
    InvalidScope(&'static str),
    #[error("invalid_target: {0}")]
    InvalidTarget(&'static str),
    /// Not the client's fault; the HTTP layer answers `500`.
    #[error(transparent)]
    Internal(#[from] Error),
}

impl From<sqlx::Error> for TokenError {
    fn from(error: sqlx::Error) -> Self {
        Self::Internal(error.into())
    }
}

impl TokenError {
    /// The `error` code of the response.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::InvalidRequest(_) => "invalid_request",
            Self::InvalidClient { .. } => "invalid_client",
            Self::InvalidGrant(_) => "invalid_grant",
            Self::UnauthorizedClient(_) => "unauthorized_client",
            Self::UnsupportedGrantType => "unsupported_grant_type",
            Self::InvalidScope(_) => "invalid_scope",
            Self::InvalidTarget(_) => "invalid_target",
            Self::Internal(_) => "server_error",
        }
    }

    /// The `error_description` of the response.
    pub const fn description(&self) -> &'static str {
        match self {
            Self::InvalidRequest(description)
            | Self::InvalidGrant(description)
            | Self::UnauthorizedClient(description)
            | Self::InvalidScope(description)
            | Self::InvalidTarget(description) => description,
            Self::InvalidClient { .. } => "client authentication failed",
            Self::UnsupportedGrantType => "the grant type is not supported",
            Self::Internal(_) => "the server failed",
        }
    }
}

/// The grant types the token endpoint supports.
enum GrantType {
    AuthorizationCode,
    RefreshToken,
    ClientCredentials,
}

/// A token just minted: its value, and the row that stores its hash.
struct Minted<T> {
    value: String,
    row: T,
}

fn out_of_range() -> TokenError {
    TokenError::Internal(Error::Io(anyhow!("time out of range")))
}

/// `at` plus `secs` seconds.
fn after(at: PrimitiveDateTime, secs: u32) -> Result<PrimitiveDateTime, TokenError> {
    at.checked_add(time::Duration::seconds(i64::from(secs)))
        .ok_or_else(out_of_range)
}

/// A client's token lifetime `secs`, at most `max`.
fn capped(secs: i32, max: u32) -> u32 {
    u32::try_from(secs).unwrap_or(0).min(max)
}

/// The parameters of a request; `invalid_request` if one repeats.
fn params_of(pairs: Vec<(String, String)>) -> Result<Params, TokenError> {
    let params = parse_params(pairs);
    if params.has_repeats() {
        return Err(TokenError::InvalidRequest("parameters must not repeat"));
    }
    Ok(params)
}

/// A new access token of `grant` for `scopes`, living `secs` from `now`.
fn mint_access(
    grant: TokenGrantId,
    scopes: Vec<String>,
    now: PrimitiveDateTime,
    secs: u32,
) -> Result<Minted<AccessTokenEntity>, TokenError> {
    let value = token::generate(ACCESS_TOKEN_PREFIX);
    let row = AccessTokenEntity {
        token_hash: token::hash(&value),
        grant_id: grant,
        scopes,
        issued_at: now,
        expires_at: after(now, secs)?,
    };
    Ok(Minted { value, row })
}

/// A new refresh token of `grant`, living `secs` from `now`.
fn mint_refresh(
    grant: TokenGrantId,
    now: PrimitiveDateTime,
    secs: i32,
) -> Result<Minted<RefreshTokenEntity>, TokenError> {
    let value = token::generate(REFRESH_TOKEN_PREFIX);
    let row = RefreshTokenEntity {
        token_hash: token::hash(&value),
        grant_id: grant,
        issued_at: now,
        expires_at: after(now, u32::try_from(secs).unwrap_or(0))?,
        used_at: None,
    };
    Ok(Minted { value, row })
}

/// Whether `error` is an insert of a grant bound to a session that ended.
fn session_ended(error: &Error) -> bool {
    matches!(
        error,
        Error::Database(sqlx::Error::Database(db)) if db.constraint() == Some("token_grant_session")
    )
}

/// The hash of `presented` when it looks like a token of the kind
/// `prefix` names.
fn token_hash(presented: &str, prefix: &str) -> Option<TokenHash> {
    (presented.len() <= MAX_TOKEN_LEN && presented.starts_with(prefix))
        .then(|| token::hash(presented))
}

impl TokenService {
    async fn connection_config(&self) -> Result<ApplicationConnectionConfig, Error> {
        self.config
            .process(LoadConfig::<ApplicationConnectionConfig>::new())
            .await
    }

    /// The OIDC client `creds` authenticate: a confidential client with
    /// one of its secrets, a public client with none.
    async fn application_client(
        &self,
        creds: &ClientCredentials,
    ) -> Result<OidcClientEntity, TokenError> {
        let invalid = TokenError::InvalidClient {
            basic: creds.is_basic(),
        };
        let Ok(id) = Uuid::parse_str(creds.id()) else {
            return Err(invalid);
        };
        let application_id = ApplicationId(id);
        let Some(client) = self.db.process(FindOidcClient { application_id }).await? else {
            return Err(invalid);
        };
        let authenticated = match (client.client_type, creds.secret()) {
            (ClientType::Confidential, Some(secret)) => {
                self.secrets
                    .process(VerifyClientSecret {
                        application: application_id,
                        value: secret.to_owned(),
                    })
                    .await?
            }
            (ClientType::Public, None) => true,
            _ => false,
        };
        if authenticated {
            Ok(client)
        } else {
            Err(invalid)
        }
    }

    /// The service account `creds` authenticate with one of its secrets.
    async fn service_account_client(
        &self,
        creds: &ClientCredentials,
    ) -> Result<ServiceAccountId, TokenError> {
        let invalid = TokenError::InvalidClient {
            basic: creds.is_basic(),
        };
        let (Ok(id), Some(secret)) = (Uuid::parse_str(creds.id()), creds.secret()) else {
            return Err(invalid);
        };
        if !secret.starts_with(SERVICE_SECRET_PREFIX) {
            return Err(invalid);
        }
        let authenticated = self
            .authenticator
            .process(Authenticate {
                bearer: secret.to_owned(),
            })
            .await;
        match authenticated {
            Ok(caller) if caller.subject() == Subject::ServiceAccount(id) => {
                Ok(ServiceAccountId(id))
            }
            Ok(_) | Err(AuthenticateError::Rejected(_)) => Err(invalid),
            Err(AuthenticateError::Internal(error)) => Err(error.into()),
        }
    }

    /// Check that tokens bound to `session` may still be issued to
    /// `member` for `application`: the session is live (recording the
    /// activity) and the application's access rule admits the member, who
    /// is therefore active.
    async fn ensure_bound(
        &self,
        member: MemberId,
        session: Uuid,
        application: ApplicationId,
    ) -> Result<(), TokenError> {
        if !self
            .sessions
            .process(KeepSessionAlive { id: session })
            .await?
        {
            return Err(TokenError::InvalidGrant("the session has ended"));
        }
        let decision = self
            .access
            .process(CheckAccess {
                member,
                resource: application_resource(application),
            })
            .await?;
        match decision {
            AccessDecision::Allow(_) => Ok(()),
            AccessDecision::Deny(_) => Err(TokenError::InvalidGrant(
                "the member may not use this application",
            )),
        }
    }

    /// An ID token of the member's `grant` for `client` with the claims
    /// `scopes` release, issued at `now`.
    async fn id_token(
        &self,
        config: &ApplicationConnectionConfig,
        client: &OidcClientEntity,
        grant: &TokenGrantEntity,
        scopes: &[String],
        nonce: Option<String>,
        now: PrimitiveDateTime,
    ) -> Result<String, TokenError> {
        let (Some(member), Some(auth_time), Some(methods)) = (
            grant.member_id,
            grant.auth_time,
            grant.auth_methods.as_deref(),
        ) else {
            return Err(TokenError::Internal(Error::Io(anyhow!(
                "an ID token needs a member's grant"
            ))));
        };
        let lifetime = capped(
            client.id_token_lifetime_secs,
            config.max_token_lifetime_secs,
        );
        let extra = self
            .claims
            .process(MemberClaims {
                member,
                application: client.application_id,
                scopes: scopes.to_vec(),
                settings: ClaimSettings::of(client),
                target: ClaimsTarget::IdToken,
            })
            .await?
            .ok_or(TokenError::InvalidGrant(
                "the member may not use this application",
            ))?;
        let claims = IdTokenClaims {
            iss: config.issuer.as_str().to_owned(),
            sub: member.0.to_string(),
            aud: client.application_id.0.to_string(),
            exp: unix_secs(after(now, lifetime)?),
            iat: unix_secs(now),
            auth_time: unix_secs(auth_time),
            nonce,
            amr: amr(methods),
            sid: grant.session_id.map(|id| id.to_string()),
            extra,
        };
        let key = self.keys.process(ActiveSigningKey).await?;
        Ok(sign_rs256(key.id, &key.private_key, JWT_TYPE, &claims)?)
    }

    /// `grant_type=authorization_code`.
    async fn exchange_code(
        &self,
        params: &Params,
        creds: &ClientCredentials,
        now: PrimitiveDateTime,
    ) -> Result<IssuedTokens, TokenError> {
        let client = self.application_client(creds).await?;
        let (Some(code), Some(redirect_uri)) =
            (params.single("code"), params.single("redirect_uri"))
        else {
            return Err(TokenError::InvalidRequest(
                "code and redirect_uri are required",
            ));
        };
        let code_verifier = params.single("code_verifier");
        if client.require_pkce && code_verifier.is_none() {
            return Err(TokenError::InvalidRequest("code_verifier is required"));
        }
        let redeemed = self
            .codes
            .process(RedeemCode {
                code: code.to_owned(),
                client: client.application_id,
                redirect_uri: redirect_uri.to_owned(),
                code_verifier: code_verifier.map(str::to_owned),
            })
            .await;
        let code = match redeemed {
            Ok(code) => code,
            Err(RedeemError::Invalid) => {
                return Err(TokenError::InvalidGrant("the code is invalid or expired"));
            }
            Err(RedeemError::Reused { grant }) => {
                self.db
                    .process(DeleteTokenGrant {
                        id: TokenGrantId(grant),
                    })
                    .await?;
                return Err(TokenError::InvalidGrant("the code was already used"));
            }
            Err(RedeemError::Internal(error)) => return Err(error.into()),
        };
        let member = MemberId(code.member_id);
        self.ensure_bound(member, code.session_id, client.application_id)
            .await?;

        let config = self.connection_config().await?;
        let grant_id = TokenGrantId(code.grant_id);
        let expires_in = capped(
            client.access_token_lifetime_secs,
            config.max_token_lifetime_secs,
        );
        let access = mint_access(grant_id, code.scopes.clone(), now, expires_in)?;
        let refresh = code
            .scopes
            .iter()
            .any(|scope| scope == OFFLINE_ACCESS)
            .then(|| mint_refresh(grant_id, now, client.refresh_token_lifetime_secs))
            .transpose()?;
        let auth_time = from_unix_ms(code.auth_time_unix_ms)
            .and_then(utc)
            .ok_or_else(out_of_range)?;
        let grant = TokenGrantEntity {
            id: grant_id,
            application_id: client.application_id,
            member_id: Some(member),
            session_id: Some(code.session_id),
            service_account_id: None,
            scopes: code.scopes,
            auth_time: Some(auth_time),
            auth_methods: Some(code.auth_methods),
            created_at: now,
            expires_at: refresh.as_ref().map_or(access.row.expires_at, |refresh| {
                refresh.row.expires_at.max(access.row.expires_at)
            }),
        };
        let id_token = self
            .id_token(&config, &client, &grant, &grant.scopes, code.nonce, now)
            .await?;
        let scopes = access.row.scopes.clone();
        let (refresh_token, refresh) = match refresh {
            Some(Minted { value, row }) => (Some(value), Some(row)),
            None => (None, None),
        };
        flows::issue(
            &self.db,
            Issue {
                grant,
                access: access.row,
                refresh,
            },
        )
        .await
        .map_err(|error| {
            if session_ended(&error) {
                TokenError::InvalidGrant("the session has ended")
            } else {
                error.into()
            }
        })?;
        Ok(IssuedTokens {
            access_token: access.value,
            expires_in,
            id_token: Some(id_token),
            refresh_token,
            scopes,
        })
    }

    /// `grant_type=refresh_token`.
    async fn refresh(
        &self,
        params: &Params,
        creds: &ClientCredentials,
        now: PrimitiveDateTime,
    ) -> Result<IssuedTokens, TokenError> {
        let client = self.application_client(creds).await?;
        let presented = params
            .single("refresh_token")
            .ok_or(TokenError::InvalidRequest("refresh_token is required"))?;
        let invalid = TokenError::InvalidGrant("the refresh token is invalid");
        let Some(old_hash) = token_hash(presented, REFRESH_TOKEN_PREFIX) else {
            return Err(invalid);
        };
        let Some(old) = self
            .db
            .process(FindRefreshToken {
                token_hash: old_hash,
            })
            .await?
        else {
            return Err(invalid);
        };
        let Some(grant) = self.db.process(FindTokenGrant { id: old.grant_id }).await? else {
            return Err(invalid);
        };
        let (Some(member), Some(session)) = (grant.member_id, grant.session_id) else {
            return Err(TokenError::InvalidGrant(
                "the refresh token was issued to another client",
            ));
        };
        if grant.application_id != client.application_id {
            return Err(TokenError::InvalidGrant(
                "the refresh token was issued to another client",
            ));
        }
        if old.used_at.is_some() {
            self.db.process(DeleteTokenGrant { id: grant.id }).await?;
            return Err(TokenError::InvalidGrant(
                "the refresh token was already used",
            ));
        }
        if old.expires_at <= now {
            return Err(TokenError::InvalidGrant("the refresh token has expired"));
        }
        let scopes = match params.single("scope") {
            Some(text) => {
                let requested = parse_scope(text);
                if !requested.iter().all(|scope| grant.scopes.contains(scope)) {
                    return Err(TokenError::InvalidScope("a scope was not granted"));
                }
                requested
            }
            None => grant.scopes.clone(),
        };
        self.ensure_bound(member, session, grant.application_id)
            .await?;

        let config = self.connection_config().await?;
        let expires_in = capped(
            client.access_token_lifetime_secs,
            config.max_token_lifetime_secs,
        );
        let access = mint_access(grant.id, scopes.clone(), now, expires_in)?;
        let refresh = mint_refresh(grant.id, now, client.refresh_token_lifetime_secs)?;
        let rotated = flows::rotate(
            &self.db,
            Rotation {
                old_hash,
                now,
                grant_expires_at: refresh.row.expires_at.max(access.row.expires_at),
                access: access.row,
                refresh: refresh.row,
            },
        )
        .await?;
        match rotated {
            RotationOutcome::Rotated => {}
            RotationOutcome::Reused => {
                return Err(TokenError::InvalidGrant(
                    "the refresh token was already used",
                ));
            }
            RotationOutcome::Gone => return Err(invalid),
        }
        let id_token = if scopes.iter().any(|scope| scope == OPENID) {
            Some(
                self.id_token(&config, &client, &grant, &scopes, None, now)
                    .await?,
            )
        } else {
            None
        };
        Ok(IssuedTokens {
            access_token: access.value,
            expires_in,
            id_token,
            refresh_token: Some(refresh.value),
            scopes,
        })
    }

    /// `grant_type=client_credentials`, for a service account.
    async fn service_account_token(
        &self,
        params: &Params,
        creds: &ClientCredentials,
        now: PrimitiveDateTime,
    ) -> Result<IssuedTokens, TokenError> {
        let account = self.service_account_client(creds).await?;
        if params
            .single("scope")
            .is_some_and(|text| !parse_scope(text).is_empty())
        {
            return Err(TokenError::InvalidScope(
                "service accounts request no scopes",
            ));
        }
        let resource = params
            .single("resource")
            .ok_or(TokenError::InvalidTarget("resource is required"))?;
        let unknown = TokenError::InvalidTarget("the resource is unknown");
        let Ok(id) = Uuid::parse_str(resource) else {
            return Err(unknown);
        };
        let application = ApplicationId(id);
        if self
            .db
            .process(FindApplication { id: application })
            .await?
            .is_none()
        {
            return Err(unknown);
        }
        let decision = self
            .access
            .process(CheckServiceAccountAccess {
                service_account: account,
                resource: application_resource(application),
            })
            .await?;
        if let AccessDecision::Deny(_) = decision {
            return Err(TokenError::InvalidTarget(
                "the service account may not use this resource",
            ));
        }

        let config = self.connection_config().await?;
        let expires_in = SERVICE_ACCOUNT_TOKEN_LIFETIME_SECS.min(config.max_token_lifetime_secs);
        let grant_id = TokenGrantId(Uuid::now_v7());
        let access = mint_access(grant_id, Vec::new(), now, expires_in)?;
        let grant = TokenGrantEntity {
            id: grant_id,
            application_id: application,
            member_id: None,
            session_id: None,
            service_account_id: Some(account),
            scopes: Vec::new(),
            auth_time: None,
            auth_methods: None,
            created_at: now,
            expires_at: access.row.expires_at,
        };
        flows::issue(
            &self.db,
            Issue {
                grant,
                access: access.row,
                refresh: None,
            },
        )
        .await?;
        Ok(IssuedTokens {
            access_token: access.value,
            expires_in,
            id_token: None,
            refresh_token: None,
            scopes: Vec::new(),
        })
    }

    /// Whether grant `id` still exists; `unauthorized_client` if it was
    /// issued to another client than `client`.
    async fn owned_grant(
        &self,
        id: TokenGrantId,
        client: &OidcClientEntity,
    ) -> Result<bool, TokenError> {
        match self.db.process(FindTokenGrant { id }).await? {
            None => Ok(false),
            Some(grant) if grant.application_id == client.application_id => Ok(true),
            Some(_) => Err(TokenError::UnauthorizedClient(
                "the token was issued to another client",
            )),
        }
    }

    /// The access token `presented`, if it is active for `client`.
    async fn active_token(
        &self,
        presented: &str,
        client: &OidcClientEntity,
    ) -> Result<Option<ActiveToken>, TokenError> {
        let Some(token_hash) = token_hash(presented, ACCESS_TOKEN_PREFIX) else {
            return Ok(None);
        };
        let Some(access) = self.db.process(FindAccessToken { token_hash }).await? else {
            return Ok(None);
        };
        if access.expires_at <= now_utc()? {
            return Ok(None);
        }
        let Some(grant) = self
            .db
            .process(FindTokenGrant {
                id: access.grant_id,
            })
            .await?
        else {
            return Ok(None);
        };
        if grant.application_id != client.application_id {
            return Ok(None);
        }
        let resource = application_resource(grant.application_id);
        let (client_id, subject, decision) = match (grant.member_id, grant.service_account_id) {
            (Some(member), _) => (
                grant.application_id.0,
                member.0,
                self.access
                    .process(CheckAccess { member, resource })
                    .await?,
            ),
            (None, Some(service_account)) => (
                service_account.0,
                service_account.0,
                self.access
                    .process(CheckServiceAccountAccess {
                        service_account,
                        resource,
                    })
                    .await?,
            ),
            // `token_grant_holder` sets exactly one.
            (None, None) => return Ok(None),
        };
        if let AccessDecision::Deny(_) = decision {
            return Ok(None);
        }
        let config = self.connection_config().await?;
        Ok(Some(ActiveToken {
            scopes: access.scopes,
            client_id,
            subject,
            audience: grant.application_id,
            issuer: config.issuer.as_str().to_owned(),
            issued_at: unix_secs(access.issued_at),
            expires_at: unix_secs(access.expires_at),
        }))
    }
}

impl Processor<ExchangeToken> for TokenService {
    type Output = IssuedTokens;
    type Error = TokenError;

    // No `err`: client errors are expected.
    #[tracing::instrument(skip_all)]
    async fn process(&self, input: ExchangeToken) -> Result<IssuedTokens, TokenError> {
        let params = params_of(input.params)?;
        let grant_type = match params.single("grant_type") {
            None => return Err(TokenError::InvalidRequest("grant_type is required")),
            Some("authorization_code") => GrantType::AuthorizationCode,
            Some("refresh_token") => GrantType::RefreshToken,
            Some("client_credentials") => GrantType::ClientCredentials,
            Some(_) => return Err(TokenError::UnsupportedGrantType),
        };
        let creds = client_credentials(&params, input.authorization.as_deref())?;
        let now = now_utc()?;
        match grant_type {
            GrantType::AuthorizationCode => self.exchange_code(&params, &creds, now).await,
            GrantType::RefreshToken => self.refresh(&params, &creds, now).await,
            GrantType::ClientCredentials => self.service_account_token(&params, &creds, now).await,
        }
    }
}

impl Processor<RevokeToken> for TokenService {
    type Output = ();
    type Error = TokenError;

    // No `err`: client errors are expected.
    #[tracing::instrument(skip_all)]
    async fn process(&self, input: RevokeToken) -> Result<(), TokenError> {
        let params = params_of(input.params)?;
        let creds = client_credentials(&params, input.authorization.as_deref())?;
        let client = self.application_client(&creds).await?;
        let presented = params
            .single("token")
            .ok_or(TokenError::InvalidRequest("token is required"))?;
        // `token_type_hint` is ignored: the prefix tells the kind.
        if let Some(token_hash) = token_hash(presented, REFRESH_TOKEN_PREFIX) {
            if let Some(refresh) = self.db.process(FindRefreshToken { token_hash }).await?
                && self.owned_grant(refresh.grant_id, &client).await?
            {
                self.db
                    .process(DeleteTokenGrant {
                        id: refresh.grant_id,
                    })
                    .await?;
            }
        } else if let Some(token_hash) = token_hash(presented, ACCESS_TOKEN_PREFIX)
            && let Some(access) = self.db.process(FindAccessToken { token_hash }).await?
            && self.owned_grant(access.grant_id, &client).await?
        {
            self.db.process(DeleteAccessToken { token_hash }).await?;
        }
        Ok(())
    }
}

impl Processor<IntrospectToken> for TokenService {
    type Output = Introspection;
    type Error = TokenError;

    // No `err`: client errors are expected.
    #[tracing::instrument(skip_all)]
    async fn process(&self, input: IntrospectToken) -> Result<Introspection, TokenError> {
        let params = params_of(input.params)?;
        let creds = client_credentials(&params, input.authorization.as_deref())?;
        // Only a confidential client authenticates with a secret.
        if creds.secret().is_none() {
            return Err(TokenError::InvalidClient { basic: false });
        }
        let client = self.application_client(&creds).await?;
        let presented = params
            .single("token")
            .ok_or(TokenError::InvalidRequest("token is required"))?;
        Ok(self
            .active_token(presented, &client)
            .await?
            .map_or(Introspection::Inactive, Introspection::Active))
    }
}

impl Processor<ExpireTokenGrants> for TokenService {
    type Output = u64;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ExpireTokenGrants) -> Result<u64, Error> {
        Ok(self
            .db
            .process(DeleteExpiredTokenGrants { now: input.now })
            .await?)
    }
}
