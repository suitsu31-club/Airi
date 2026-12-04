//! `OidcMetadataService`: the documents relying parties fetch to learn
//! about this provider, rendered as JSON and cached in Redis for 60 s.
//!
//! - The JWKS document (RFC 7517): the public halves of every published
//!   signing key.
//! - The discovery document (OpenID Connect Discovery 1.0): the issuer and
//!   the endpoints, listing only what is implemented.

use crate::config::{ApplicationConnectionConfig, Issuer};
use crate::entities::redis::document::{
    CachedDocument, DISCOVERY_DOCUMENT, DOCUMENTS, JWKS_DOCUMENT,
};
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

    /// The cached document `name`, or `render`'s, cached.
    async fn cached(
        &self,
        name: &str,
        render: impl Future<Output = Result<String, Error>>,
    ) -> Result<String, Error> {
        if let Some(cached) = self.redis.process(DOCUMENTS.get(name)).await? {
            return Ok(cached.json);
        }
        let json = render.await?;
        self.redis
            .process(DOCUMENTS.put(name, CachedDocument { json: json.clone() }))
            .await?;
        Ok(json)
    }
}

/// The JWKS document, `{"keys":[…]}`.
pub struct RenderJwks;

/// The discovery document.
pub struct RenderDiscovery;

/// The discovery document of `issuer`. Every URL in it starts with the
/// issuer. Only what is implemented is listed.
pub fn discovery_document(issuer: &Issuer) -> serde_json::Value {
    json!({
        "issuer": issuer.as_str(),
        "authorization_endpoint": issuer.endpoint("/authorize"),
        "jwks_uri": issuer.endpoint("/jwks"),
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "scopes_supported": SUPPORTED_SCOPES,
        "code_challenge_methods_supported": ["S256"],
        "id_token_signing_alg_values_supported": [ALGORITHM],
        "authorization_response_iss_parameter_supported": true,
        "request_parameter_supported": false,
        // The default is `true`, so it must be said.
        "request_uri_parameter_supported": false,
    })
}

impl Processor<RenderJwks> for OidcMetadataService {
    type Output = String;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: RenderJwks) -> Result<String, Error> {
        self.cached(JWKS_DOCUMENT, async {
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
        self.cached(DISCOVERY_DOCUMENT, async {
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
        assert!(document.get("token_endpoint").is_none());
    }
}
