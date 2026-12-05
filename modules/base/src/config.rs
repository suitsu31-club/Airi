//! Module configuration.
//!
//! Put the strongly typed configuration for this module here. Configuration
//! is stored as JSON in `base.module_config` (one row per key) and cached in
//! Redis. Services read it with
//! [`ConfigLoader`](crate::services::config::ConfigLoader) and change it with
//! [`ConfigUpdater`](crate::services::config::ConfigUpdater), which drops the
//! cached copy; the management CLI seeds the defaults.
//!
//! Define a `serde`-(de)serializable struct that implements `Default` and bind
//! it to a stable config key with [`ModuleConfig`]:

use crate::ModuleConfig;
use crate::services::config::ConfigEntry;
use serde::{Deserialize, Serialize};
use url::Url;

/// Every setting of this module, seeded and edited by `manage-tool`.
pub const CONFIGS: &[ConfigEntry] = &[
    ConfigEntry::of::<SiteMetadataConfig>(),
    ConfigEntry::of::<AuditConfig>(),
];

/// `@base/audit`: how long the audit log keeps a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AuditConfig {
    /// Seconds. The retention job deletes records that happened this long
    /// ago.
    pub delete_records_older_than: u32,
}

impl Default for AuditConfig {
    fn default() -> Self {
        Self {
            delete_records_older_than: 180 * 24 * 60 * 60,
        }
    }
}

impl ModuleConfig for AuditConfig {
    const CONFIG_PREFIX: &'static str = "@base";
    const CONFIG_KEY: &'static str = "audit";
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RegisterMode {
    PublicAvailable,
    #[default]
    OnlyInvited,
    Close,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SiteMetadataConfig {
    pub site_name: String,
    pub site_description: String,
    pub site_register_mode: RegisterMode,
    /// BCP 47 tag of the site's default locale; recipients without one get it.
    pub default_locale: String,
    /// Origin of the web frontend. Browsers are redirected to its pages
    /// (sign-in, consent) and to no other origin.
    pub web_origin: WebOrigin,
}

impl Default for SiteMetadataConfig {
    fn default() -> Self {
        Self {
            site_name: "Airi".to_owned(),
            site_description:
                "Open-source IdP for clubs and small business. This is the default description. Change the description to start yours."
                    .to_owned(),
            site_register_mode: RegisterMode::default(),
            default_locale: "en".to_owned(),
            // The development server of the web frontend.
            web_origin: WebOrigin("http://localhost:5173".to_owned()),
        }
    }
}

impl ModuleConfig for SiteMetadataConfig {
    const CONFIG_PREFIX: &'static str = "@base";
    const CONFIG_KEY: &'static str = "site_metadata";
}

/// A web origin: scheme, host and, unless it is the scheme's default, port
/// (`https://id.example.com`, `http://localhost:5173`), in the form browsers
/// send as `Origin`. No path, not even a trailing `/`; an internationalized
/// host is in its `xn--` form.
///
/// The form is canonical, so two origins are the same exactly when their
/// strings are equal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct WebOrigin(String);

#[derive(Debug, thiserror::Error)]
#[error("{0:?} is not a web origin such as `https://id.example.com`")]
pub struct InvalidWebOrigin(String);

impl WebOrigin {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for WebOrigin {
    type Error = InvalidWebOrigin;

    fn try_from(origin: String) -> Result<Self, Self::Error> {
        let canonical = Url::parse(&origin)
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"))
            .map(|url| url.origin().ascii_serialization());
        if canonical.as_deref() == Some(origin.as_str()) {
            Ok(Self(origin))
        } else {
            Err(InvalidWebOrigin(origin))
        }
    }
}

impl From<WebOrigin> for String {
    fn from(origin: WebOrigin) -> Self {
        origin.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin(text: &str) -> Result<WebOrigin, InvalidWebOrigin> {
        WebOrigin::try_from(text.to_owned())
    }

    #[test]
    fn canonical_origins_are_accepted() {
        for text in [
            "https://id.example.com",
            "https://id.example.com:8443",
            "http://localhost:5173",
            "http://[::1]:5173",
        ] {
            assert_eq!(origin(text).unwrap().as_str(), text);
        }
    }

    #[test]
    fn anything_else_is_rejected() {
        for text in [
            "",
            "id.example.com",
            "https://id.example.com/",
            "https://id.example.com/sign-in",
            "https://id.example.com?next=1",
            "https://id.example.com:443",
            "https://ID.example.com",
            "https://user@id.example.com",
            "ftp://id.example.com",
            "javascript:alert(1)",
        ] {
            assert!(origin(text).is_err(), "{text:?}");
        }
    }

    #[test]
    fn the_default_origin_is_canonical() {
        let default = SiteMetadataConfig::default().web_origin;
        assert_eq!(origin(default.as_str()).unwrap(), default);
    }
}
