//! Upstream providers, the parts without I/O: the settings rules, PKCE,
//! the checks an ID token must pass, and where the callback sends the
//! browser.

use base::config::WebOrigin;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Deserializer};
use sha2::{Digest, Sha256};
use std::convert::Infallible;
use url::{Host, Url};
use wakuwaku::proof::{DeniedReason, PureVerifier, ValidateError};

/// The issuer breaks [`is_issuer`].
pub static INVALID_ISSUER: DeniedReason = DeniedReason(
    "must be an https URL (http only on a loopback host) without query, fragment or credentials, at most 2048 bytes",
);
/// The client ID breaks [`is_client_id`].
pub static INVALID_CLIENT_ID: DeniedReason =
    DeniedReason("must be 1-512 printable ASCII characters without spaces");
/// The client secret breaks [`is_client_secret`].
pub static INVALID_CLIENT_SECRET: DeniedReason =
    DeniedReason("must be 1-512 printable ASCII characters");

/// Whether a provider endpoint at `url` is safe to send secrets to and to
/// trust the answer of: `https`, or `http` on a loopback host (a provider
/// on the same machine, in development). Skipping the ID token's signature
/// relies on it.
pub fn is_secure_endpoint(url: &Url) -> bool {
    match url.scheme() {
        "https" => url.host().is_some(),
        "http" => match url.host() {
            Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        },
        _ => false,
    }
}

/// An OpenID issuer: a [secure](is_secure_endpoint) URL without query,
/// fragment or credentials, at most 2048 bytes, written as `url` writes
/// it, so it compares byte for byte with the `iss` of ID tokens.
pub fn is_issuer(text: &str) -> bool {
    let Ok(url) = Url::parse(text) else {
        return false;
    };
    text.len() <= 2048
        && is_secure_endpoint(&url)
        && url.query().is_none()
        && url.fragment().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        // `url` adds a `/` to a bare origin; an issuer is compared as typed.
        && (url.as_str() == text || url.as_str().strip_suffix('/') == Some(text))
}

/// The discovery document of `issuer` (OpenID Connect Discovery 1.0 §4).
pub fn discovery_url(issuer: &str) -> Option<Url> {
    Url::parse(&format!(
        "{}/.well-known/openid-configuration",
        issuer.trim_end_matches('/')
    ))
    .ok()
}

/// A client ID: 1–512 printable ASCII characters, no spaces.
pub fn is_client_id(text: &str) -> bool {
    (1..=512).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_graphic())
}

/// A client secret: 1–512 printable ASCII characters, spaces allowed
/// (`VSCHAR`, RFC 6749 appendix A).
pub fn is_client_secret(text: &str) -> bool {
    (1..=512).contains(&text.len()) && text.bytes().all(|b| (0x20..=0x7e).contains(&b))
}

/// What a provider calls an account, as a link keeps it: trimmed, 1–320
/// characters without control characters; `None` for anything else.
pub fn identity_label(text: &str) -> Option<String> {
    let text = text.trim();
    ((1..=320).contains(&text.chars().count()) && !text.chars().any(char::is_control))
        .then(|| text.to_owned())
}

/// Evidence that a string is an issuer ([`is_issuer`]).
#[derive(Debug)]
pub struct ValidIssuer(());

/// Evidence that a string is a client ID ([`is_client_id`]).
#[derive(Debug)]
pub struct ValidClientId(());

/// Evidence that a string is a client secret ([`is_client_secret`]).
#[derive(Debug)]
pub struct ValidClientSecret(());

fn check_issuer(text: &str) -> Result<ValidIssuer, ValidateError<Infallible>> {
    if is_issuer(text) {
        Ok(ValidIssuer(()))
    } else {
        Err(ValidateError::Deny(INVALID_ISSUER))
    }
}

fn check_client_id(text: &str) -> Result<ValidClientId, ValidateError<Infallible>> {
    if is_client_id(text) {
        Ok(ValidClientId(()))
    } else {
        Err(ValidateError::Deny(INVALID_CLIENT_ID))
    }
}

fn check_client_secret(text: &str) -> Result<ValidClientSecret, ValidateError<Infallible>> {
    if is_client_secret(text) {
        Ok(ValidClientSecret(()))
    } else {
        Err(ValidateError::Deny(INVALID_CLIENT_SECRET))
    }
}

/// The check for issuers.
pub static VALID_ISSUER: PureVerifier<String, ValidIssuer, str> = PureVerifier::new(check_issuer);
/// The check for client IDs.
pub static VALID_CLIENT_ID: PureVerifier<String, ValidClientId, str> =
    PureVerifier::new(check_client_id);
/// The check for client secrets.
pub static VALID_CLIENT_SECRET: PureVerifier<String, ValidClientSecret, str> =
    PureVerifier::new(check_client_secret);

/// 32 random bytes in unpadded base64url (43 characters): a PKCE
/// `code_verifier` (RFC 7636 §4.1) or an OpenID `nonce`.
pub fn random_value() -> String {
    let mut bytes = [0_u8; 32];
    rand::fill(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// The `S256` `code_challenge` of `verifier` (RFC 7636 §4.2).
pub fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// The `aud` claim: one audience, or several.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum Audience {
    One(String),
    Many(Vec<String>),
}

impl Audience {
    fn contains(&self, client_id: &str) -> bool {
        match self {
            Self::One(audience) => audience == client_id,
            Self::Many(audiences) => audiences.iter().any(|audience| audience == client_id),
        }
    }

    const fn several(&self) -> bool {
        matches!(self, Self::Many(audiences) if audiences.len() > 1)
    }
}

/// The claims of an ID token this client reads.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct IdTokenClaims {
    pub iss: String,
    pub sub: String,
    pub aud: Audience,
    pub azp: Option<String>,
    /// Unix seconds.
    pub exp: i64,
    pub nonce: Option<String>,
    pub email: Option<String>,
    #[serde(default, deserialize_with = "lenient_bool")]
    pub email_verified: Option<bool>,
    pub name: Option<String>,
    pub preferred_username: Option<String>,
}

/// A boolean claim, also as the strings `"true"` and `"false"` some
/// providers send.
pub fn lenient_bool<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<bool>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Lenient {
        Bool(bool),
        Text(String),
    }
    Ok(match Option::<Lenient>::deserialize(deserializer)? {
        Some(Lenient::Bool(value)) => Some(value),
        Some(Lenient::Text(text)) => match text.as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        },
        None => None,
    })
}

/// The claims of the compact JWS `token`, without checking its signature;
/// `None` when it isn't one. The token comes straight from the token
/// endpoint over TLS, which OpenID Connect Core 1.0 §3.1.3.7 (6) accepts
/// in place of the signature.
pub fn id_token_claims(token: &str) -> Option<IdTokenClaims> {
    let mut parts = token.split('.');
    let (Some(_header), Some(payload), Some(_signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    let payload = URL_SAFE_NO_PAD.decode(payload).ok()?;
    serde_json::from_slice(&payload).ok()
}

/// Why an ID token was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum IdTokenError {
    #[error("the ID token is from another issuer")]
    Issuer,
    #[error("the ID token is for another client")]
    Audience,
    #[error("the ID token has expired")]
    Expired,
    #[error("the ID token does not carry the request's nonce")]
    Nonce,
    #[error("the ID token names no subject")]
    Subject,
}

/// How far the provider's clock may be ahead of ours, in seconds.
const CLOCK_SKEW_SECS: i64 = 60;

/// Check `claims` as OpenID Connect Core 1.0 §3.1.3.7 asks of a client
/// that requested them with `nonce`, at `now` (Unix seconds).
pub fn check_id_token(
    claims: &IdTokenClaims,
    issuer: &str,
    client_id: &str,
    nonce: &str,
    now: i64,
) -> Result<(), IdTokenError> {
    if claims.iss != issuer {
        return Err(IdTokenError::Issuer);
    }
    let azp_ok = match &claims.azp {
        Some(azp) => azp == client_id,
        None => !claims.aud.several(),
    };
    if !claims.aud.contains(client_id) || !azp_ok {
        return Err(IdTokenError::Audience);
    }
    if claims.exp.saturating_add(CLOCK_SKEW_SECS) <= now {
        return Err(IdTokenError::Expired);
    }
    if claims.nonce.as_deref() != Some(nonce) {
        return Err(IdTokenError::Nonce);
    }
    if claims.sub.is_empty() || claims.sub.len() > 255 {
        return Err(IdTokenError::Subject);
    }
    Ok(())
}

/// How an upstream authorization ended, as the callback tells the page it
/// returns to in its `upstream` query parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallbackOutcome {
    /// The account counted in the sign-in flow, or was linked.
    Accepted,
    /// The account signs nobody in: it is linked to no member (or to
    /// another one than the flow's), and no invitation or verified address
    /// links it.
    Rejected,
    /// The account is linked to another member already.
    Taken,
    /// The visitor turned the provider down.
    Cancelled,
    /// Anything else: the authorization ran out, began in another browser,
    /// or the provider failed.
    Failed,
}

impl CallbackOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Rejected => "rejected",
            Self::Taken => "taken",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }
}

/// The URL the callback sends the browser to: `return_to`, a path on
/// `origin`, with `upstream=<outcome>` added to its query.
pub fn callback_location(origin: &WebOrigin, return_to: &str, outcome: CallbackOutcome) -> String {
    let base = Url::parse(origin.as_str()).and_then(|base| base.join(return_to));
    match base {
        Ok(mut url) => {
            url.query_pairs_mut()
                .append_pair("upstream", outcome.as_str());
            url.into()
        }
        Err(_) => format!("{}/?upstream={}", origin.as_str(), outcome.as_str()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issuers_are_secure_urls_kept_as_typed() {
        for ok in [
            "https://accounts.google.com",
            "https://id.example.com/realms/club",
            "https://tenant.auth0.com/",
            "http://localhost:8080",
            "http://127.0.0.1:9000/oidc",
        ] {
            assert!(is_issuer(ok), "{ok}");
        }
        for bad in [
            "",
            "accounts.google.com",
            "http://accounts.google.com",
            "https://id.example.com?tenant=a",
            "https://id.example.com#x",
            "https://user:pass@id.example.com",
            "ftp://id.example.com",
            // Not as `url` writes it: compared byte for byte, it would never
            // match an `iss`.
            "https://ID.example.com",
            "https://id.example.com:443",
        ] {
            assert!(!is_issuer(bad), "{bad}");
        }
    }

    #[test]
    fn discovery_drops_a_trailing_slash() {
        assert_eq!(
            discovery_url("https://tenant.auth0.com/").unwrap().as_str(),
            "https://tenant.auth0.com/.well-known/openid-configuration"
        );
        assert_eq!(
            discovery_url("https://id.example.com/realms/club")
                .unwrap()
                .as_str(),
            "https://id.example.com/realms/club/.well-known/openid-configuration"
        );
    }

    #[test]
    fn client_credentials() {
        assert!(is_client_id("123-abc.apps.googleusercontent.com"));
        assert!(!is_client_id("a b"));
        assert!(!is_client_id(""));
        assert!(!is_client_id(&"a".repeat(513)));
        assert!(is_client_secret("s3cr et"));
        assert!(!is_client_secret("tab\there"));
        assert!(!is_client_secret(""));
    }

    #[test]
    fn labels_are_trimmed_and_bounded() {
        assert_eq!(identity_label(" ann "), Some("ann".to_owned()));
        assert_eq!(identity_label("   "), None);
        assert_eq!(identity_label("a\u{7}b"), None);
        assert_eq!(identity_label(&"é".repeat(321)), None);
    }

    #[test]
    fn the_pkce_challenge_follows_rfc_7636() {
        // RFC 7636 appendix B.
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let verifier = random_value();
        assert_eq!(verifier.len(), 43);
        assert_ne!(verifier, random_value());
    }

    fn token(claims: &serde_json::Value) -> String {
        let encode = |value: &serde_json::Value| URL_SAFE_NO_PAD.encode(value.to_string());
        format!(
            "{}.{}.sig",
            encode(&serde_json::json!({"alg": "RS256"})),
            encode(claims)
        )
    }

    fn claims(extra: serde_json::Value) -> IdTokenClaims {
        let mut claims = serde_json::json!({
            "iss": "https://op.example",
            "sub": "248289761001",
            "aud": "client",
            "exp": 2_000,
            "nonce": "n-0S6",
        });
        if let (Some(claims), Some(extra)) = (claims.as_object_mut(), extra.as_object()) {
            claims.extend(extra.clone());
        }
        id_token_claims(&token(&claims)).unwrap()
    }

    fn check(claims: &IdTokenClaims) -> Result<(), IdTokenError> {
        check_id_token(claims, "https://op.example", "client", "n-0S6", 1_000)
    }

    #[test]
    fn an_id_token_for_this_request_passes() {
        let parsed = claims(serde_json::json!({
            "email": "ann@example.com",
            "email_verified": "true",
        }));
        assert_eq!(check(&parsed), Ok(()));
        assert_eq!(parsed.email_verified, Some(true));
        let several = claims(serde_json::json!({"aud": ["client", "api"], "azp": "client"}));
        assert_eq!(check(&several), Ok(()));
    }

    #[test]
    fn an_id_token_for_anything_else_is_refused() {
        for (extra, error) in [
            (
                serde_json::json!({"iss": "https://op.example/"}),
                IdTokenError::Issuer,
            ),
            (serde_json::json!({"aud": "other"}), IdTokenError::Audience),
            (
                serde_json::json!({"aud": ["client", "api"]}),
                IdTokenError::Audience,
            ),
            (
                serde_json::json!({"aud": ["client", "api"], "azp": "api"}),
                IdTokenError::Audience,
            ),
            (serde_json::json!({"exp": 900}), IdTokenError::Expired),
            (serde_json::json!({"nonce": "other"}), IdTokenError::Nonce),
            (serde_json::json!({"nonce": null}), IdTokenError::Nonce),
            (serde_json::json!({"sub": ""}), IdTokenError::Subject),
        ] {
            assert_eq!(check(&claims(extra.clone())), Err(error), "{extra}");
        }
        // A minute of clock skew is forgiven.
        assert_eq!(check(&claims(serde_json::json!({"exp": 950}))), Ok(()));
    }

    #[test]
    fn only_a_compact_jws_has_claims() {
        assert!(id_token_claims("a.b").is_none());
        assert!(id_token_claims("a.b.c.d.e").is_none());
        assert!(id_token_claims("a.!!.c").is_none());
    }

    #[test]
    fn the_callback_returns_to_the_page_with_its_outcome() {
        let origin = WebOrigin::try_from("https://id.example.com".to_owned()).unwrap();
        assert_eq!(
            callback_location(&origin, "/sign-in", CallbackOutcome::Accepted),
            "https://id.example.com/sign-in?upstream=accepted"
        );
        assert_eq!(
            callback_location(&origin, "/account?tab=links#top", CallbackOutcome::Taken),
            "https://id.example.com/account?tab=links&upstream=taken#top"
        );
    }
}
