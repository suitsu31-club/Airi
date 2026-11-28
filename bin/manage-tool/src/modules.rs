//! The modules this tool manages. Each module lists its own settings
//! (`config::CONFIGS`) and topics (`events::TOPICS`); adding a module is one
//! line in each list below.

use base::events::TopicSpec;
use base::services::config::ConfigEntry;

const CONFIGS: &[&[ConfigEntry]] = &[base::config::CONFIGS, mailer::config::CONFIGS];

const TOPICS: &[&[TopicSpec]] = &[base::events::TOPICS, mailer::events::TOPICS];

/// Every setting of every module.
pub fn configs() -> impl Iterator<Item = &'static ConfigEntry> {
    CONFIGS.iter().copied().flatten()
}

/// Every topic of every module.
pub fn topics() -> impl Iterator<Item = &'static TopicSpec> {
    TOPICS.iter().copied().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// A key listed twice would make `config get` and `config set` pick one
    /// of two types at random.
    #[test]
    fn config_keys_are_unique() {
        let mut seen = HashSet::new();
        for key in configs().map(ConfigEntry::full_key) {
            assert!(seen.insert(key.clone()), "config key {key} is listed twice");
        }
    }

    /// A topic listed twice would be provisioned with whichever partition
    /// count comes first.
    #[test]
    fn topic_names_are_unique() {
        let mut seen = HashSet::new();
        for topic in topics() {
            assert!(seen.insert(topic.name), "topic {} is listed twice", topic.name);
        }
    }
}
