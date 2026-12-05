//! The provider side of an upstream sign-in: OpenID discovery, the
//! authorization request, the code exchange and reading the profile.
//!
//! The tokens a provider issues stay in this module's locals: the profile
//! is read with them, then they are dropped. Nothing stores or logs them.

use crate::entities::db::upstream_provider::UpstreamKind;
use crate::entities::redis::upstream::PendingEndpoints;
use crate::utils::upstream::{
    IdTokenClaims, IdTokenError, check_id_token, discovery_url, id_token_claims,
    is_secure_endpoint, lenient_bool,
};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use url::Url;
use url::form_urlencoded::{Serializer, byte_serialize};

/// How long one request to a provider may take.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// GitHub's endpoints (OAuth apps and GitHub apps alike).
const GITHUB_AUTHORIZE: &str = "https://github.com/login/oauth/authorize";
const GITHUB_TOKEN: &str = "https://github.com/login/oauth/access_token";
const GITHUB_USER: &str = "https://api.github.com/user";
const GITHUB_EMAILS: &str = "https://api.github.com/user/emails";

/// Discord's endpoints.
const DISCORD_AUTHORIZE: &str = "https://discord.com/oauth2/authorize";
const DISCORD_TOKEN: &str = "https://discord.com/api/oauth2/token";
const DISCORD_USER: &str = "https://discord.com/api/users/@me";

/// Google's issuer; everything else comes from its discovery document.
pub(crate) const GOOGLE_ISSUER: &str = "https://accounts.google.com";

/// Why talking to a provider failed.
#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("the request to the provider failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("the provider answered {0} at {1}")]
    Status(u16, &'static str),
    #[error("the provider's {0} is not what this client expects")]
    Malformed(&'static str),
    #[error("the provider's {0} is not https")]
    Insecure(&'static str),
    #[error("the discovery document names another issuer")]
    IssuerMismatch,
    #[error(transparent)]
    IdToken(#[from] IdTokenError),
}

/// A provider's endpoints, as an authorization begins.
#[derive(Debug, Clone)]
pub(crate) struct Endpoints {
    pub authorization: Url,
    pub scopes: &'static str,
    pub finish: PendingEndpoints,
}

/// What a provider says about the account that signed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpstreamProfile {
    /// The provider's stable ID of the account.
    pub subject: String,
    pub email: Option<String>,
    /// The provider vouches that the account controls `email`.
    pub email_verified: bool,
    /// A display name.
    pub name: Option<String>,
    /// What the account is called there: a username, else an address.
    pub label: Option<String>,
}

/// The OpenID Provider Metadata this client reads.
#[derive(Debug, Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    userinfo_endpoint: Option<String>,
    token_endpoint_auth_methods_supported: Option<Vec<String>>,
}

/// A successful token response; only the parts this client uses.
#[derive(Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    id_token: Option<String>,
}

/// The OpenID UserInfo claims this client reads.
#[derive(Debug, Deserialize)]
struct UserInfo {
    sub: String,
    email: Option<String>,
    #[serde(default, deserialize_with = "lenient_bool")]
    email_verified: Option<bool>,
    name: Option<String>,
    preferred_username: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GithubUser {
    id: i64,
    login: String,
    name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct GithubEmail {
    pub email: String,
    pub primary: bool,
    pub verified: bool,
}

#[derive(Debug, Deserialize)]
struct DiscordUser {
    id: String,
    username: String,
    global_name: Option<String>,
    email: Option<String>,
    verified: Option<bool>,
}

/// The account's primary address on GitHub, and whether GitHub verified
/// it; `None` when it has none (or keeps them private from the app).
pub(crate) fn github_primary_email(emails: &[GithubEmail]) -> Option<(String, bool)> {
    emails
        .iter()
        .find(|email| email.primary)
        .map(|email| (email.email.clone(), email.verified))
}

/// `url` parsed, if it is a [secure](is_secure_endpoint) endpoint.
fn secure(url: &str, what: &'static str) -> Result<Url, ProviderError> {
    let parsed = Url::parse(url).map_err(|_| ProviderError::Malformed(what))?;
    if is_secure_endpoint(&parsed) {
        Ok(parsed)
    } else {
        Err(ProviderError::Insecure(what))
    }
}

/// `value` as `application/x-www-form-urlencoded` writes it, as client
/// credentials are encoded before HTTP Basic (RFC 6749 §2.3.1).
fn form_encoded(value: &str) -> String {
    byte_serialize(value.as_bytes()).collect()
}

/// Talks to upstream providers over HTTPS.
#[derive(Clone)]
pub struct ProviderClient {
    http: reqwest::Client,
}

impl ProviderClient {
    /// A client that follows no redirect and gives every request
    /// [`REQUEST_TIMEOUT`].
    pub fn new() -> reqwest::Result<Self> {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(REQUEST_TIMEOUT)
            .user_agent(concat!("Airi/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self { http })
    }

    /// The endpoints of a provider of `kind`, found at `issuer` for OpenID
    /// Connect.
    pub(crate) async fn endpoints(
        &self,
        kind: UpstreamKind,
        issuer: Option<&str>,
    ) -> Result<Endpoints, ProviderError> {
        let fixed = |authorization: &str, token: &str, scopes| {
            Ok(Endpoints {
                authorization: secure(authorization, "authorization endpoint")?,
                scopes,
                finish: PendingEndpoints {
                    token: token.to_owned(),
                    userinfo: None,
                    issuer: None,
                    basic_auth: false,
                },
            })
        };
        match kind {
            UpstreamKind::Oidc => {
                let issuer = issuer.ok_or(ProviderError::Malformed("issuer"))?;
                self.discover(issuer).await
            }
            UpstreamKind::Google => self.discover(GOOGLE_ISSUER).await,
            UpstreamKind::Github => fixed(GITHUB_AUTHORIZE, GITHUB_TOKEN, "read:user user:email"),
            UpstreamKind::Discord => fixed(DISCORD_AUTHORIZE, DISCORD_TOKEN, "identify email"),
        }
    }

    /// The endpoints in the discovery document of `issuer`.
    async fn discover(&self, issuer: &str) -> Result<Endpoints, ProviderError> {
        let url = discovery_url(issuer).ok_or(ProviderError::Malformed("issuer"))?;
        let document: Discovery = self.read(self.http.get(url), "discovery document").await?;
        if document.issuer != issuer {
            return Err(ProviderError::IssuerMismatch);
        }
        let token = secure(&document.token_endpoint, "token endpoint")?;
        let userinfo = document
            .userinfo_endpoint
            .map(|url| secure(&url, "userinfo endpoint"))
            .transpose()?;
        // client_secret_basic is the default when the document lists none
        // (OpenID Connect Discovery 1.0 §3).
        let basic_auth = document
            .token_endpoint_auth_methods_supported
            .is_none_or(|methods| {
                methods.iter().any(|method| method == "client_secret_basic")
                    || !methods.iter().any(|method| method == "client_secret_post")
            });
        Ok(Endpoints {
            authorization: secure(&document.authorization_endpoint, "authorization endpoint")?,
            scopes: "openid email profile",
            finish: PendingEndpoints {
                token: token.into(),
                userinfo: userinfo.map(Into::into),
                issuer: Some(document.issuer),
                basic_auth,
            },
        })
    }

    /// The authorization request to send the browser to: the code flow
    /// with PKCE (`S256`), `state`, and `nonce` for OpenID Connect.
    pub(crate) fn authorization_url(
        endpoints: &Endpoints,
        client_id: &str,
        redirect_uri: &str,
        state: &str,
        code_challenge: &str,
        nonce: Option<&str>,
    ) -> Url {
        let mut url = endpoints.authorization.clone();
        {
            let mut query = url.query_pairs_mut();
            query
                .append_pair("response_type", "code")
                .append_pair("client_id", client_id)
                .append_pair("redirect_uri", redirect_uri)
                .append_pair("scope", endpoints.scopes)
                .append_pair("state", state)
                .append_pair("code_challenge", code_challenge)
                .append_pair("code_challenge_method", "S256");
            if let Some(nonce) = nonce {
                query.append_pair("nonce", nonce);
            }
        }
        url
    }

    /// Send `request`; its JSON body, if the answer is a success.
    async fn read<T: DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
        what: &'static str,
    ) -> Result<T, ProviderError> {
        let response = request.header(ACCEPT, "application/json").send().await?;
        let status = response.status();
        if !status.is_success() {
            return Err(ProviderError::Status(status.as_u16(), what));
        }
        let body = response.bytes().await?;
        serde_json::from_slice(&body).map_err(|_| ProviderError::Malformed(what))
    }

    /// Exchange `code` at the token endpoint, and read the profile of the
    /// account it was issued for. `nonce` is the one the request carried,
    /// for OpenID Connect.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn finish(
        &self,
        kind: UpstreamKind,
        endpoints: &PendingEndpoints,
        client_id: &str,
        client_secret: &str,
        redirect_uri: &str,
        code: &str,
        code_verifier: &str,
        nonce: Option<&str>,
    ) -> Result<UpstreamProfile, ProviderError> {
        let body = {
            let mut form = Serializer::new(String::new());
            form.append_pair("grant_type", "authorization_code")
                .append_pair("code", code)
                .append_pair("redirect_uri", redirect_uri)
                .append_pair("code_verifier", code_verifier);
            if !endpoints.basic_auth {
                form.append_pair("client_id", client_id)
                    .append_pair("client_secret", client_secret);
            }
            form.finish()
        };
        let mut request = self.http.post(secure(&endpoints.token, "token endpoint")?);
        if endpoints.basic_auth {
            let credentials = format!(
                "{}:{}",
                form_encoded(client_id),
                form_encoded(client_secret)
            );
            request = request.header(
                AUTHORIZATION,
                format!("Basic {}", STANDARD.encode(credentials)),
            );
        }
        let tokens: TokenResponse = self
            .read(
                request
                    .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(body),
                "token response",
            )
            .await?;
        let access_token = tokens
            .access_token
            .ok_or(ProviderError::Malformed("token response"))?;
        match kind {
            UpstreamKind::Oidc | UpstreamKind::Google => {
                let id_token = tokens
                    .id_token
                    .ok_or(ProviderError::Malformed("token response"))?;
                self.openid_profile(endpoints, client_id, nonce, &id_token, &access_token)
                    .await
            }
            UpstreamKind::Github => self.github_profile(&access_token).await,
            UpstreamKind::Discord => self.discord_profile(&access_token).await,
        }
    }

    /// The profile in the ID token, and in the UserInfo endpoint when the
    /// token carries no address.
    async fn openid_profile(
        &self,
        endpoints: &PendingEndpoints,
        client_id: &str,
        nonce: Option<&str>,
        id_token: &str,
        access_token: &str,
    ) -> Result<UpstreamProfile, ProviderError> {
        let claims: IdTokenClaims =
            id_token_claims(id_token).ok_or(ProviderError::Malformed("ID token"))?;
        let issuer = endpoints
            .issuer
            .as_deref()
            .ok_or(ProviderError::Malformed("issuer"))?;
        let nonce = nonce.ok_or(ProviderError::Malformed("nonce"))?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
            });
        check_id_token(&claims, issuer, client_id, nonce, now)?;
        let mut profile = UpstreamProfile {
            label: claims
                .preferred_username
                .clone()
                .or_else(|| claims.email.clone()),
            subject: claims.sub,
            email_verified: claims.email.is_some() && claims.email_verified == Some(true),
            email: claims.email,
            name: claims.name,
        };
        if let (None, Some(userinfo)) = (&profile.email, &endpoints.userinfo) {
            let info: UserInfo = self
                .read(
                    self.http
                        .get(secure(userinfo, "userinfo endpoint")?)
                        .bearer_auth(access_token),
                    "userinfo response",
                )
                .await?;
            // OpenID Connect Core 1.0 §5.3.2: another subject's answer is
            // not this account's.
            if info.sub != profile.subject {
                return Err(ProviderError::Malformed("userinfo response"));
            }
            profile.email_verified = info.email.is_some() && info.email_verified == Some(true);
            profile.label = profile
                .label
                .or(info.preferred_username)
                .or_else(|| info.email.clone());
            profile.email = info.email;
            profile.name = profile.name.or(info.name);
        }
        Ok(profile)
    }

    async fn github_profile(&self, access_token: &str) -> Result<UpstreamProfile, ProviderError> {
        let user: GithubUser = self
            .read(
                self.http.get(GITHUB_USER).bearer_auth(access_token),
                "GitHub user",
            )
            .await?;
        // An app the member granted no `user:email` can't list addresses:
        // the account then has none here.
        let emails: Vec<GithubEmail> = self
            .read(
                self.http.get(GITHUB_EMAILS).bearer_auth(access_token),
                "GitHub emails",
            )
            .await
            .unwrap_or_default();
        let (email, email_verified) = github_primary_email(&emails).unzip();
        Ok(UpstreamProfile {
            subject: user.id.to_string(),
            email,
            email_verified: email_verified.unwrap_or(false),
            name: user.name.or_else(|| Some(user.login.clone())),
            label: Some(user.login),
        })
    }

    async fn discord_profile(&self, access_token: &str) -> Result<UpstreamProfile, ProviderError> {
        let user: DiscordUser = self
            .read(
                self.http.get(DISCORD_USER).bearer_auth(access_token),
                "Discord user",
            )
            .await?;
        Ok(UpstreamProfile {
            subject: user.id,
            email_verified: user.email.is_some() && user.verified == Some(true),
            email: user.email,
            name: user.global_name.or_else(|| Some(user.username.clone())),
            label: Some(user.username),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_primary_github_address_is_the_accounts() {
        let email = |email: &str, primary, verified| GithubEmail {
            email: email.to_owned(),
            primary,
            verified,
        };
        assert_eq!(
            github_primary_email(&[
                email("old@example.com", false, true),
                email("ann@example.com", true, false),
            ]),
            Some(("ann@example.com".to_owned(), false))
        );
        assert_eq!(
            github_primary_email(&[email("old@example.com", false, true)]),
            None
        );
    }

    #[test]
    fn the_authorization_request_carries_pkce_state_and_nonce() {
        let endpoints = Endpoints {
            authorization: Url::parse("https://op.example/authorize?prompt=login").unwrap(),
            scopes: "openid email profile",
            finish: PendingEndpoints {
                token: "https://op.example/token".to_owned(),
                userinfo: None,
                issuer: Some("https://op.example".to_owned()),
                basic_auth: true,
            },
        };
        let url = ProviderClient::authorization_url(
            &endpoints,
            "client",
            "https://id.example.com/upstream/callback",
            "ust_state",
            "challenge",
            Some("nonce"),
        );
        let query: Vec<(String, String)> = url.query_pairs().into_owned().collect();
        let get = |name: &str| {
            query
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        // The provider's own parameters stay.
        assert_eq!(get("prompt"), Some("login"));
        assert_eq!(get("response_type"), Some("code"));
        assert_eq!(get("client_id"), Some("client"));
        assert_eq!(
            get("redirect_uri"),
            Some("https://id.example.com/upstream/callback")
        );
        assert_eq!(get("scope"), Some("openid email profile"));
        assert_eq!(get("state"), Some("ust_state"));
        assert_eq!(get("code_challenge"), Some("challenge"));
        assert_eq!(get("code_challenge_method"), Some("S256"));
        assert_eq!(get("nonce"), Some("nonce"));
    }

    #[test]
    fn basic_credentials_are_form_encoded_first() {
        assert_eq!(form_encoded("a:b c+d"), "a%3Ab+c%2Bd");
    }
}
