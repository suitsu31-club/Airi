//! Module configuration, stored in `base.module_config` and read through
//! [`ConfigLoader`](base::services::config::ConfigLoader).

use base::ModuleConfig;
use base::services::config::ConfigEntry;
use serde::{Deserialize, Serialize};

/// Every setting of this module, seeded and edited by `manage-tool`.
pub const CONFIGS: &[ConfigEntry] = &[ConfigEntry::of::<MembershipConfig>()];

/// `@membership/lifecycle`.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct MembershipConfig {
    /// Days a deleted member or service account stays restorable before the
    /// purge job deletes it for good.
    pub purge_after_days: u32,
}

impl Default for MembershipConfig {
    fn default() -> Self {
        Self {
            purge_after_days: 30,
        }
    }
}

impl ModuleConfig for MembershipConfig {
    const CONFIG_PREFIX: &'static str = "@membership";
    const CONFIG_KEY: &'static str = "lifecycle";
}
