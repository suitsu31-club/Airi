//! Module configuration, stored in `base.module_config` and read through
//! [`ConfigLoader`](base::services::config::ConfigLoader).

use base::ModuleConfig;
use base::services::config::ConfigEntry;
use serde::{Deserialize, Serialize};

/// Every setting of this module, seeded and edited by `manage-tool`.
pub const CONFIGS: &[ConfigEntry] = &[ConfigEntry::of::<ApplicationConnectionConfig>()];

/// `@connection/application_connection`: how applications connect.
#[derive(Debug, Clone, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct ApplicationConnectionConfig {
    /// The longest lifetime, in seconds, of the access and ID tokens of
    /// every client; a client asks for at most this much. Also how long a
    /// retiring signing key stays published, so every token it signed can
    /// still be verified.
    pub max_token_lifetime_secs: u32,
}

impl Default for ApplicationConnectionConfig {
    fn default() -> Self {
        Self {
            // 1 day.
            max_token_lifetime_secs: 86_400,
        }
    }
}

impl ModuleConfig for ApplicationConnectionConfig {
    const CONFIG_PREFIX: &'static str = "@connection";
    const CONFIG_KEY: &'static str = "application_connection";
}
