//! The userinfo endpoint (OpenID Connect Core §5.3): the claims about the
//! member an access token was issued for, as its scopes release them.
//! The token comes as a bearer token (RFC 6750 §2.1) or as the
//! `access_token` form parameter (§2.2), not both.

use super::{OPENID, TokenService, params_of, token_hash};
use crate::entities::db::oidc_client::FindOidcClient;
use crate::entities::db::token::{FindAccessToken, FindTokenGrant};
use crate::services::claims::{ClaimSettings, ClaimsTarget, MemberClaims};
use crate::services::{application_resource, now_utc};
use crate::utils::token::ACCESS_TOKEN_PREFIX;
use base::Error;
use kanau::processor::Processor;
use membership::services::access_rule::{AccessDecision, CheckAccess};
use serde_json::{Map, Value};

/// A request to the userinfo endpoint: its `Authorization` header, if any,
/// and its form parameters (empty for a GET).
pub struct GetUserInfo {
    pub authorization: Option<String>,
    pub params: Vec<(String, String)>,
}

/// Why a userinfo request failed (RFC 6750 §3.1).
#[derive(Debug, thiserror::Error)]
pub enum UserInfoError {
    /// No token at all: the answer is a bare challenge.
    #[error("no access token")]
    MissingToken,
    #[error("invalid_request: {0}")]
    InvalidRequest(&'static str),
    /// Unknown, expired or revoked, or its member may no longer use the
    /// application.
    #[error("invalid_token")]
    InvalidToken,
    /// The token lacks the `openid` scope.
    #[error("insufficient_scope")]
    InsufficientScope,
    /// Not the client's fault; the HTTP layer answers `500`.
    #[error(transparent)]
    Internal(#[from] Error),
}

impl From<sqlx::Error> for UserInfoError {
    fn from(error: sqlx::Error) -> Self {
        Self::Internal(error.into())
    }
}

impl UserInfoError {
    /// The `error` code of the challenge; `None` when there is none.
    pub const fn code(&self) -> Option<&'static str> {
        match self {
            Self::MissingToken => None,
            Self::InvalidRequest(_) => Some("invalid_request"),
            Self::InvalidToken => Some("invalid_token"),
            Self::InsufficientScope => Some("insufficient_scope"),
            Self::Internal(_) => Some("server_error"),
        }
    }

    /// The `error_description` of the challenge.
    pub const fn description(&self) -> &'static str {
        match self {
            Self::MissingToken => "no access token",
            Self::InvalidRequest(description) => description,
            Self::InvalidToken => "the access token is invalid or expired",
            Self::InsufficientScope => "the access token lacks the openid scope",
            Self::Internal(_) => "the server failed",
        }
    }
}

/// The token of a bearer `Authorization` header: the scheme is `Bearer`
/// in any case and the token is not empty.
fn bearer(header: &str) -> Option<&str> {
    let (scheme, token) = header.split_once(' ')?;
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then_some(token)
}

impl Processor<GetUserInfo> for TokenService {
    type Output = Map<String, Value>;
    type Error = UserInfoError;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: GetUserInfo) -> Result<Map<String, Value>, UserInfoError> {
        let params = params_of(input.params)
            .map_err(|_| UserInfoError::InvalidRequest("parameters must not repeat"))?;
        let header = input.authorization.as_deref().and_then(bearer);
        let token = match (header, params.single("access_token")) {
            (Some(_), Some(_)) => {
                return Err(UserInfoError::InvalidRequest("send the access token once"));
            }
            (Some(token), None) | (None, Some(token)) => token,
            (None, None) => return Err(UserInfoError::MissingToken),
        };
        let token_hash =
            token_hash(token, ACCESS_TOKEN_PREFIX).ok_or(UserInfoError::InvalidToken)?;
        let access = self
            .db
            .process(FindAccessToken { token_hash })
            .await?
            .ok_or(UserInfoError::InvalidToken)?;
        if access.expires_at <= now_utc()? {
            return Err(UserInfoError::InvalidToken);
        }
        let grant = self
            .db
            .process(FindTokenGrant {
                id: access.grant_id,
            })
            .await?
            .ok_or(UserInfoError::InvalidToken)?;
        // A service account's token has no scopes, so it ends here too.
        if !access.scopes.iter().any(|scope| scope == OPENID) {
            return Err(UserInfoError::InsufficientScope);
        }
        let member = grant.member_id.ok_or(UserInfoError::InvalidToken)?;
        let decision = self
            .access
            .process(CheckAccess {
                member,
                resource: application_resource(grant.application_id),
            })
            .await?;
        if let AccessDecision::Deny(_) = decision {
            return Err(UserInfoError::InvalidToken);
        }
        let client = self
            .db
            .process(FindOidcClient {
                application_id: grant.application_id,
            })
            .await?
            .ok_or(UserInfoError::InvalidToken)?;
        let mut claims = self
            .claims
            .process(MemberClaims {
                member,
                application: grant.application_id,
                scopes: access.scopes,
                settings: ClaimSettings::of(&client),
                target: ClaimsTarget::UserInfo,
            })
            .await?
            .ok_or(UserInfoError::InvalidToken)?;
        // Never set by the claims service: `sub` is reserved.
        claims.insert("sub".to_owned(), Value::from(member.0.to_string()));
        Ok(claims)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bearer_header_is_read_in_any_case() {
        assert_eq!(bearer("Bearer act_x"), Some("act_x"));
        assert_eq!(bearer("bEaReR act_x"), Some("act_x"));
        assert_eq!(bearer("Bearer "), None);
        assert_eq!(bearer("Basic abc"), None);
        assert_eq!(bearer("Bearer"), None);
    }
}
