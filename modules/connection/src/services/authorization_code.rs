//! `AuthorizationCodeService`: the one-time codes `/authorize` hands the
//! client, redeemed by the token endpoint
//! ([`TokenService`](crate::services::token::TokenService)) with the PKCE
//! verifier.
//!
//! A code lives 60 seconds and is redeemed once. Redeeming spends it before
//! anything else is checked (`SET NX` decides between concurrent
//! redemptions), so a failed attempt burns it too. A code redeemed again is
//! [`RedeemError::Reused`] with its `grant_id`: every token the token
//! endpoint issues carries the grant, and on reuse it revokes them (RFC 6749
//! §4.1.2). This service issues no tokens itself.

use crate::entities::db::application::ApplicationId;
use crate::entities::redis::authorization::{CODES, ClaimCode, CodeState, FindSpentCode};
use crate::utils::token::{self, CODE_PREFIX, MAX_TOKEN_LEN};
use aws_lc_rs::digest::{SHA256, digest};
use base::entities::redis::RedisDb;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use kanau::processor::Processor;
use uuid::Uuid;
use wakuwaku::entity::ReadWrite;

/// Issues and redeems authorization codes.
#[derive(Clone)]
pub struct AuthorizationCodeService {
    redis: RedisDb<ReadWrite>,
}

impl AuthorizationCodeService {
    pub const fn new(redis: RedisDb<ReadWrite>) -> Self {
        Self { redis }
    }
}

/// Issue a code for `grant`; outputs its value.
pub struct IssueCode {
    pub grant: CodeState,
}

/// Redeem `code` for `client`, which must send the same `redirect_uri` and
/// the PKCE verifier of the code's challenge; none if the code has none.
pub struct RedeemCode {
    pub code: String,
    pub client: ApplicationId,
    pub redirect_uri: String,
    pub code_verifier: Option<String>,
}

/// Why a code was not redeemed.
#[derive(Debug, thiserror::Error)]
pub enum RedeemError {
    /// Unknown, expired, or not this client's, redirect URI's or
    /// verifier's (`invalid_grant`).
    #[error("invalid code")]
    Invalid,
    /// Redeemed before: the token endpoint deletes the grant it issued.
    #[error("code reused")]
    Reused { grant: Uuid },
    #[error(transparent)]
    Internal(#[from] base::Error),
}

impl From<redis::RedisError> for RedeemError {
    fn from(error: redis::RedisError) -> Self {
        Self::Internal(error.into())
    }
}

/// Whether `verifier` is a valid PKCE verifier (RFC 7636 §4.1: 43–128 of
/// `[A-Za-z0-9-._~]`) whose S256 challenge is `challenge`.
pub fn pkce_s256_matches(verifier: &str, challenge: &str) -> bool {
    (43..=128).contains(&verifier.len())
        && verifier
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._~".contains(&byte))
        && URL_SAFE_NO_PAD.encode(digest(&SHA256, verifier.as_bytes())) == challenge
}

impl Processor<IssueCode> for AuthorizationCodeService {
    type Output = String;
    type Error = base::Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: IssueCode) -> Result<String, base::Error> {
        let code = token::generate(CODE_PREFIX);
        self.redis
            .process(CODES.put(&token::hash(&code), input.grant))
            .await?;
        Ok(code)
    }
}

impl Processor<RedeemCode> for AuthorizationCodeService {
    type Output = CodeState;
    type Error = RedeemError;

    // No `err`: invalid and reused codes are expected.
    #[tracing::instrument(skip_all)]
    async fn process(&self, input: RedeemCode) -> Result<CodeState, RedeemError> {
        if input.code.len() > MAX_TOKEN_LEN {
            return Err(RedeemError::Invalid);
        }
        let hash = token::hash(&input.code);
        let Some(code) = self.redis.process(CODES.get(&hash)).await? else {
            return match self.redis.process(FindSpentCode { hash }).await? {
                Some(grant) => Err(RedeemError::Reused { grant }),
                None => Err(RedeemError::Invalid),
            };
        };
        let claimed = self
            .redis
            .process(ClaimCode {
                hash,
                grant: code.grant_id,
            })
            .await?;
        if !claimed {
            return Err(RedeemError::Reused {
                grant: code.grant_id,
            });
        }
        self.redis.process(CODES.remove(&hash)).await?;
        let pkce_holds = match (&code.code_challenge, &input.code_verifier) {
            (Some(challenge), Some(verifier)) => pkce_s256_matches(verifier, challenge),
            (None, None) => true,
            // A verifier for a code issued without a challenge (a
            // downgrade), or none for one issued with it.
            _ => false,
        };
        if code.application_id == input.client.0
            && code.redirect_uri == input.redirect_uri
            && pkce_holds
        {
            Ok(code)
        } else {
            Err(RedeemError::Invalid)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 7636, Appendix B.
    const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

    #[test]
    fn the_rfc_7636_vector_matches() {
        assert!(pkce_s256_matches(VERIFIER, CHALLENGE));
        assert!(!pkce_s256_matches(VERIFIER, VERIFIER));
    }

    #[test]
    fn a_malformed_verifier_never_matches() {
        assert!(!pkce_s256_matches(&VERIFIER[..42], CHALLENGE));
        assert!(!pkce_s256_matches(&"a".repeat(129), CHALLENGE));
        let spaced = format!("{} ", &VERIFIER[..42]);
        assert!(!pkce_s256_matches(&spaced, CHALLENGE));
    }
}
