//! `OidcMetadataService`: the documents relying parties fetch to learn
//! about this provider, rendered as JSON and cached in Redis for 60 s.
//!
//! - The JWKS document (RFC 7517): the public halves of every published
//!   signing key.
//! - The discovery document (OpenID Connect Discovery 1.0): the issuer and
//!   the endpoints, listing only what is implemented.

use crate::config::{ApplicationConnectionConfig, Issuer};
use crate::entities::redis::document::{DISCOVERY_DOCUMENT, JWKS_DOCUMENT};
use crate::services::cached_document;
use crate::services::saml::{SAML_METADATA_PATH, SAML_SLO_PATH, SAML_SSO_PATH};
use crate::services::signing_key::{PublishedSigningKeys, SigningKeyService};
use crate::services::spec::SUPPORTED_SCOPES;
use crate::utils::signing_key::ALGORITHM;
use base::Error;
use base::entities::redis::RedisDb;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::message::SerializeError;
use kanau::processor::Processor;
use serde_json::json;
use wakuwaku::entity::ReadWrite;

/// Renders and caches the OIDC documents.
#[derive(Clone)]
pub struct OidcMetadataService {
    config: ConfigLoader,
    redis: RedisDb<ReadWrite>,
    keys: SigningKeyService,
}

impl OidcMetadataService {
    pub const fn new(
        config: ConfigLoader,
        redis: RedisDb<ReadWrite>,
        keys: SigningKeyService,
    ) -> Self {
        Self {
            config,
            redis,
            keys,
        }
    }
}

/// The JWKS document, `{"keys":[…]}`.
pub struct RenderJwks;

/// The discovery document.
pub struct RenderDiscovery;

/// The discovery document's path under the issuer.
pub const DISCOVERY_PATH: &str = "/.well-known/openid-configuration";
/// The JWKS document's path under the issuer.
pub const JWKS_PATH: &str = "/jwks";
/// The authorization endpoint's path under the issuer.
pub const AUTHORIZE_PATH: &str = "/authorize";
/// The token endpoint's path under the issuer.
pub const TOKEN_PATH: &str = "/token";
/// The revocation endpoint's path under the issuer.
pub const REVOKE_PATH: &str = "/revoke";
/// The introspection endpoint's path under the issuer.
pub const INTROSPECT_PATH: &str = "/introspect";
/// The userinfo endpoint's path under the issuer.
pub const USERINFO_PATH: &str = "/userinfo";
/// The end-session (RP-initiated logout) endpoint's path under the issuer.
pub const END_SESSION_PATH: &str = "/end_session";
/// The forward-auth endpoint's path for Caddy and Traefik.
pub const FORWARD_AUTH_PATH: &str = "/forward-auth/verify";
/// The forward-auth endpoint's path for nginx's `auth_request`.
pub const FORWARD_AUTH_NGINX_PATH: &str = "/forward-auth/nginx";

/// Where relying parties and reverse proxies find this provider, as an
/// administrator configures them.
#[derive(Debug, Clone)]
pub struct ProviderEndpoints {
    pub issuer: String,
    pub discovery_url: String,
    pub jwks_uri: String,
    pub authorization_endpoint: String,
    pub userinfo_endpoint: String,
    pub end_session_endpoint: String,
    pub scopes_supported: Vec<String>,
    pub forward_auth_endpoint: String,
    pub forward_auth_nginx_endpoint: String,
    /// The SAML IdP's entity ID: also its metadata URL.
    pub saml_entity_id: String,
    pub saml_metadata_url: String,
    /// Where SAML service providers send authentication requests.
    pub saml_sso_url: String,
    /// Where SAML service providers send logout requests.
    pub saml_slo_url: String,
}

/// The endpoints of the provider whose issuer is `issuer`.
pub fn provider_endpoints(issuer: &Issuer) -> ProviderEndpoints {
    ProviderEndpoints {
        issuer: issuer.as_str().to_owned(),
        discovery_url: issuer.endpoint(DISCOVERY_PATH),
        jwks_uri: issuer.endpoint(JWKS_PATH),
        authorization_endpoint: issuer.endpoint(AUTHORIZE_PATH),
        userinfo_endpoint: issuer.endpoint(USERINFO_PATH),
        end_session_endpoint: issuer.endpoint(END_SESSION_PATH),
        scopes_supported: SUPPORTED_SCOPES.iter().map(|s| (*s).to_owned()).collect(),
        forward_auth_endpoint: issuer.endpoint(FORWARD_AUTH_PATH),
        forward_auth_nginx_endpoint: issuer.endpoint(FORWARD_AUTH_NGINX_PATH),
        saml_entity_id: issuer.endpoint(SAML_METADATA_PATH),
        saml_metadata_url: issuer.endpoint(SAML_METADATA_PATH),
        saml_sso_url: issuer.endpoint(SAML_SSO_PATH),
        saml_slo_url: issuer.endpoint(SAML_SLO_PATH),
    }
}

/// The discovery document of `issuer`. Every URL in it starts with the
/// issuer. Only what is implemented is listed.
pub fn discovery_document(issuer: &Issuer) -> serde_json::Value {
    let endpoints = provider_endpoints(issuer);
    json!({
        "issuer": endpoints.issuer,
        "authorization_endpoint": endpoints.authorization_endpoint,
        "token_endpoint": issuer.endpoint(TOKEN_PATH),
        "revocation_endpoint": issuer.endpoint(REVOKE_PATH),
        "introspection_endpoint": issuer.endpoint(INTROSPECT_PATH),
        "userinfo_endpoint": endpoints.userinfo_endpoint,
        "end_session_endpoint": endpoints.end_session_endpoint,
        "jwks_uri": endpoints.jwks_uri,
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "scopes_supported": endpoints.scopes_supported,
        "claims_supported": [
            "sub", "iss", "aud", "exp", "iat", "auth_time", "nonce", "amr", "sid", "name",
            "preferred_username", "locale", "updated_at", "email", "email_verified", "groups",
            "roles",
        ],
        "code_challenge_methods_supported": ["S256"],
        "grant_types_supported": ["authorization_code", "refresh_token", "client_credentials"],
        "token_endpoint_auth_methods_supported":
            ["client_secret_basic", "client_secret_post", "none"],
        "revocation_endpoint_auth_methods_supported":
            ["client_secret_basic", "client_secret_post", "none"],
        "introspection_endpoint_auth_methods_supported":
            ["client_secret_basic", "client_secret_post"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": [ALGORITHM],
        "authorization_response_iss_parameter_supported": true,
        "request_parameter_supported": false,
        // The default is `true`, so it must be said.
        "request_uri_parameter_supported": false,
        "backchannel_logout_supported": true,
        "backchannel_logout_session_supported": true,
        "frontchannel_logout_supported": false,
    })
}

impl Processor<RenderJwks> for OidcMetadataService {
    type Output = String;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: RenderJwks) -> Result<String, Error> {
        cached_document(&self.redis, JWKS_DOCUMENT, async {
            let keys = self.keys.process(PublishedSigningKeys).await?;
            Ok(serde_json::to_string(&json!({ "keys": keys })).map_err(SerializeError::from)?)
        })
        .await
    }
}

impl Processor<RenderDiscovery> for OidcMetadataService {
    type Output = String;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: RenderDiscovery) -> Result<String, Error> {
        cached_document(&self.redis, DISCOVERY_DOCUMENT, async {
            let config = self
                .config
                .process(LoadConfig::<ApplicationConnectionConfig>::new())
                .await?;
            Ok(discovery_document(&config.issuer).to_string())
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_url_of_the_discovery_document_starts_with_the_issuer() {
        let issuer = Issuer::try_from("https://id.example.com/oidc".to_owned()).unwrap();
        let document = discovery_document(&issuer);
        assert_eq!(document["issuer"], "https://id.example.com/oidc");
        assert_eq!(document["jwks_uri"], "https://id.example.com/oidc/jwks");
        assert_eq!(
            document["authorization_endpoint"],
            "https://id.example.com/oidc/authorize"
        );
        assert_eq!(
            document["id_token_signing_alg_values_supported"],
            json!(["RS256"])
        );
        assert_eq!(
            document["code_challenge_methods_supported"],
            json!(["S256"])
        );
        assert_eq!(document["request_uri_parameter_supported"], false);
        for (name, value) in document.as_object().unwrap() {
            if let Some(url) = value
                .as_str()
                .filter(|_| name.ends_with("_uri") || name.ends_with("_endpoint"))
            {
                assert!(url.starts_with(issuer.as_str()), "{name}");
            }
        }
        assert_eq!(
            document["token_endpoint"],
            "https://id.example.com/oidc/token"
        );
        assert_eq!(
            document["userinfo_endpoint"],
            "https://id.example.com/oidc/userinfo"
        );
        assert_eq!(
            document["end_session_endpoint"],
            "https://id.example.com/oidc/end_session"
        );
    }

    #[test]
    fn provider_endpoints_match_the_discovery_document() {
        let issuer = Issuer::try_from("https://id.example.com/oidc".to_owned()).unwrap();
        let endpoints = provider_endpoints(&issuer);
        let document = discovery_document(&issuer);
        assert_eq!(
            endpoints.discovery_url,
            "https://id.example.com/oidc/.well-known/openid-configuration"
        );
        assert_eq!(document["jwks_uri"], endpoints.jwks_uri.as_str());
        assert_eq!(
            document["authorization_endpoint"],
            endpoints.authorization_endpoint.as_str()
        );
        assert_eq!(
            document["scopes_supported"],
            json!(endpoints.scopes_supported)
        );
        assert_eq!(
            endpoints.saml_metadata_url,
            "https://id.example.com/oidc/saml/metadata"
        );
        assert_eq!(endpoints.saml_entity_id, endpoints.saml_metadata_url);
        assert_eq!(
            endpoints.saml_sso_url,
            "https://id.example.com/oidc/saml/sso"
        );
        assert_eq!(
            endpoints.saml_slo_url,
            "https://id.example.com/oidc/saml/slo"
        );
    }
}
