//! Module configuration, stored in `base.module_config` and read through
//! [`ConfigLoader`](base::services::config::ConfigLoader).

use base::ModuleConfig;
use base::services::config::ConfigEntry;
use serde::{Deserialize, Serialize};
use url::Url;

/// Every setting of this module, seeded and edited by `manage-tool`.
pub const CONFIGS: &[ConfigEntry] = &[
    ConfigEntry::of::<ApplicationConnectionConfig>(),
    ConfigEntry::of::<SigningKeyConfig>(),
    ConfigEntry::of::<WebhookConfig>(),
];

/// `@connection/application_connection`: how applications connect.
#[derive(Debug, Clone, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct ApplicationConnectionConfig {
    /// The longest lifetime, in seconds, of the access and ID tokens of
    /// every client; a client asks for at most this much. Also how long a
    /// retiring signing key stays published, so every token it signed can
    /// still be verified.
    pub max_token_lifetime_secs: u32,
    /// The OIDC issuer: the URL relying parties know this provider by, and
    /// the base of every endpoint the discovery document lists. The public
    /// HTTP listener serves those endpoints at its root; a reverse proxy
    /// strips the issuer's path, if it has one.
    pub issuer: Issuer,
}

impl Default for ApplicationConnectionConfig {
    fn default() -> Self {
        Self {
            // 1 day.
            max_token_lifetime_secs: 86_400,
            // The default `HTTP_LISTEN` port on this machine.
            issuer: Issuer("http://localhost:8000".to_owned()),
        }
    }
}

impl ModuleConfig for ApplicationConnectionConfig {
    const CONFIG_PREFIX: &'static str = "@connection";
    const CONFIG_KEY: &'static str = "application_connection";
}

/// The shortest effective activation delay of a signing key, in seconds:
/// the 60 s the JWKS document stays in Redis, plus the 300 s relying parties
/// may cache it over HTTP, with a margin.
pub const MIN_ACTIVATION_DELAY_SECS: u64 = 600;

/// `@connection/signing_key`: how the keys that sign tokens rotate.
///
/// A new key is created `rotation_period_secs` after the active one became
/// active, published at once, and becomes active
/// `max(activation_delay_secs, MIN_ACTIVATION_DELAY_SECS)` after it was
/// created, so relying parties have fetched it before it signs anything.
/// The previous key stays published for
/// `ApplicationConnectionConfig::max_token_lifetime_secs` more.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct SigningKeyConfig {
    pub rotation_period_secs: u64,
    pub activation_delay_secs: u64,
}

impl SigningKeyConfig {
    /// The activation delay in effect, in seconds.
    pub fn effective_activation_delay_secs(self) -> u64 {
        self.activation_delay_secs.max(MIN_ACTIVATION_DELAY_SECS)
    }
}

impl Default for SigningKeyConfig {
    fn default() -> Self {
        Self {
            // 90 days.
            rotation_period_secs: 7_776_000,
            // 1 hour.
            activation_delay_secs: 3600,
        }
    }
}

impl ModuleConfig for SigningKeyConfig {
    const CONFIG_PREFIX: &'static str = "@connection";
    const CONFIG_KEY: &'static str = "signing_key";
}

/// `@connection/webhook`: how lifecycle webhooks are delivered.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct WebhookConfig {
    /// Deliver to loopback, private and link-local addresses, and over plain
    /// `http`. For development; off in production.
    pub allow_private_targets: bool,
    /// Seconds after which the retention job deletes a delivery that is no
    /// longer pending.
    pub delete_deliveries_older_than: u64,
}

impl Default for WebhookConfig {
    fn default() -> Self {
        Self {
            allow_private_targets: false,
            // 30 days.
            delete_deliveries_older_than: 2_592_000,
        }
    }
}

impl ModuleConfig for WebhookConfig {
    const CONFIG_PREFIX: &'static str = "@connection";
    const CONFIG_KEY: &'static str = "webhook";
}

/// An OIDC issuer: an `http` or `https` URL without credentials, query,
/// fragment or trailing `/` (`https://id.example.com`,
/// `https://id.example.com/oidc`), in the form `url` serializes it. Relying
/// parties compare it byte for byte with the `iss` of every token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Issuer(String);

#[derive(Debug, thiserror::Error)]
#[error("{0:?} is not an issuer such as `https://id.example.com`")]
pub struct InvalidIssuer(String);

impl Issuer {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The URL of the endpoint at `path` (starting with `/`) under the
    /// issuer.
    pub fn endpoint(&self, path: &str) -> String {
        format!("{}{path}", self.0)
    }
}

impl TryFrom<String> for Issuer {
    type Error = InvalidIssuer;

    fn try_from(issuer: String) -> Result<Self, Self::Error> {
        let valid = Url::parse(&issuer).ok().is_some_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
                && !issuer.ends_with('/')
                && url.as_str().trim_end_matches('/') == issuer
        });
        if valid {
            Ok(Self(issuer))
        } else {
            Err(InvalidIssuer(issuer))
        }
    }
}

impl From<Issuer> for String {
    fn from(issuer: Issuer) -> Self {
        issuer.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issuers_are_canonical_urls_without_a_trailing_slash() {
        for good in [
            "https://id.example.com",
            "https://id.example.com/oidc",
            "http://localhost:8000",
        ] {
            assert!(Issuer::try_from(good.to_owned()).is_ok(), "{good}");
        }
        for bad in [
            "https://id.example.com/",
            "https://x/?a",
            "https://id.example.com#f",
            "https://user:pw@id.example.com",
            "ftp://id.example.com",
            "https://ID.example.com",
            "https://id.example.com:443",
            "id.example.com",
        ] {
            assert!(Issuer::try_from(bad.to_owned()).is_err(), "{bad}");
        }
    }

    #[test]
    fn endpoints_hang_off_the_issuer() {
        let issuer = Issuer::try_from("https://id.example.com/oidc".to_owned()).unwrap();
        assert_eq!(issuer.endpoint("/jwks"), "https://id.example.com/oidc/jwks");
    }

    #[test]
    fn the_default_issuer_is_valid() {
        let issuer = ApplicationConnectionConfig::default().issuer;
        assert!(Issuer::try_from(String::from(issuer)).is_ok());
    }
}
