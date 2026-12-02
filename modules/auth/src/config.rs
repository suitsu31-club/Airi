//! Module configuration, stored in `base.module_config` and read through
//! [`ConfigLoader`](base::services::config::ConfigLoader).

use base::ModuleConfig;
use base::services::config::ConfigEntry;
use serde::{Deserialize, Serialize};

/// Every setting of this module, seeded and edited by `manage-tool`.
pub const CONFIGS: &[ConfigEntry] = &[ConfigEntry::of::<SessionConfig>()];

/// `@auth/session`: how long a session lives.
///
/// An idle lifetime under 60 s behaves as 60 s: a cached session is not
/// checked against it again until its cache entry expires.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct SessionConfig {
    /// Seconds without a request after which a session ends.
    pub idle_lifetime_secs: u64,
    /// Seconds after sign-in at which a session ends, however active. Fixed
    /// for each session when it is created.
    pub absolute_lifetime_secs: u64,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            // 7 days.
            idle_lifetime_secs: 604_800,
            // 30 days.
            absolute_lifetime_secs: 2_592_000,
        }
    }
}

impl ModuleConfig for SessionConfig {
    const CONFIG_PREFIX: &'static str = "@auth";
    const CONFIG_KEY: &'static str = "session";
}
