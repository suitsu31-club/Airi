//! Module configuration, stored in `base.module_config` and read through
//! [`ConfigLoader`](base::services::config::ConfigLoader).

use base::ModuleConfig;
use base::services::config::ConfigEntry;
use serde::{Deserialize, Serialize};

/// Every setting of this module, seeded and edited by `manage-tool`.
pub const CONFIGS: &[ConfigEntry] = &[
    ConfigEntry::of::<EmailConfig>(),
    ConfigEntry::of::<DeliveryConfig>(),
    ConfigEntry::of::<InboxConfig>(),
];

/// `@notification/email`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EmailConfig {
    /// Name of the `mailer` SMTP sender notices go out as. `None`: `mailer`
    /// stores each message as sent and never delivers it.
    pub sender: Option<String>,
}

impl ModuleConfig for EmailConfig {
    const CONFIG_PREFIX: &'static str = "@notification";
    const CONFIG_KEY: &'static str = "email";
}

/// `@notification/delivery`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeliveryConfig {
    /// Seconds. The retention job deletes the rendered message of a finished
    /// delivery created this long ago.
    pub delete_message_older_than: u32,
}

impl Default for DeliveryConfig {
    fn default() -> Self {
        Self {
            delete_message_older_than: 30 * 24 * 60 * 60,
        }
    }
}

impl ModuleConfig for DeliveryConfig {
    const CONFIG_PREFIX: &'static str = "@notification";
    const CONFIG_KEY: &'static str = "delivery";
}

/// `@notification/inbox`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InboxConfig {
    /// Seconds. The retention job deletes inbox items, read or not, created
    /// this long ago.
    pub delete_items_older_than: u32,
}

impl Default for InboxConfig {
    fn default() -> Self {
        Self {
            delete_items_older_than: 90 * 24 * 60 * 60,
        }
    }
}

impl ModuleConfig for InboxConfig {
    const CONFIG_PREFIX: &'static str = "@notification";
    const CONFIG_KEY: &'static str = "inbox";
}
