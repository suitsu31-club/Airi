//! Module configuration, stored in `base.module_config` and read through
//! [`ConfigLoader`](base::services::config::ConfigLoader).

use base::ModuleConfig;
use base::services::config::ConfigEntry;
use serde::{Deserialize, Serialize};

/// Every setting of this module, seeded and edited by `manage-tool`.
pub const CONFIGS: &[ConfigEntry] = &[
    ConfigEntry::of::<MembershipConfig>(),
    ConfigEntry::of::<InvitationConfig>(),
    ConfigEntry::of::<JoinRequestConfig>(),
];

/// `@membership/lifecycle`.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct MembershipConfig {
    /// Days a deleted member or service account stays restorable before the
    /// purge job deletes it for good.
    pub purge_after_days: u32,
    /// Days before a membership or grant window closes that its holder is
    /// told (`MembershipExpiring` / `GrantExpiring`). `0` tells no one.
    pub expiry_notice_days: u32,
}

impl Default for MembershipConfig {
    fn default() -> Self {
        Self {
            purge_after_days: 30,
            expiry_notice_days: 7,
        }
    }
}

impl ModuleConfig for MembershipConfig {
    const CONFIG_PREFIX: &'static str = "@membership";
    const CONFIG_KEY: &'static str = "lifecycle";
}

/// `@membership/invitation`: how long a new member may take to enrol, and
/// how often a client may try invitation tokens.
///
/// A member an invitation created stays `invited` until `auth` enrols its
/// first credential. Once it has been so for `enrolment_hours`, the purge
/// job deletes it, unless it is the member of an individual invitation that
/// hasn't expired.
///
/// One client address (a /64 for IPv6) may inspect or redeem invitations
/// `max_attempts` times, regained evenly over `find_time_secs`. A count or
/// duration of `0` behaves as `1`.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct InvitationConfig {
    /// Hours a member an invitation created has to finish enrolment.
    pub enrolment_hours: u32,
    /// Attempts one client address may make.
    pub max_attempts: u32,
    /// Seconds over which a client address regains its attempts.
    pub find_time_secs: u64,
}

impl Default for InvitationConfig {
    fn default() -> Self {
        Self {
            enrolment_hours: 24,
            max_attempts: 30,
            // 10 minutes.
            find_time_secs: 600,
        }
    }
}

impl ModuleConfig for InvitationConfig {
    const CONFIG_PREFIX: &'static str = "@membership";
    const CONFIG_KEY: &'static str = "invitation";
}

/// `@membership/join_request`: how long a request to join a group waits,
/// how long a closed one is kept, and how often a member may ask.
///
/// A pending request expires `expire_after_days` after it was submitted.
/// The retention job deletes approved, rejected and expired requests
/// `keep_closed_days` after they closed. One member may submit
/// `max_submissions` requests, regained evenly over `find_time_secs`. A
/// count or duration of `0` behaves as `1`.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct JoinRequestConfig {
    /// Days a pending request waits for an approver.
    pub expire_after_days: u32,
    /// Days a closed request is kept.
    pub keep_closed_days: u32,
    /// Submissions one member may make.
    pub max_submissions: u32,
    /// Seconds over which a member regains its submissions.
    pub find_time_secs: u64,
}

impl Default for JoinRequestConfig {
    fn default() -> Self {
        Self {
            expire_after_days: 14,
            keep_closed_days: 90,
            max_submissions: 10,
            // A day.
            find_time_secs: 86_400,
        }
    }
}

impl ModuleConfig for JoinRequestConfig {
    const CONFIG_PREFIX: &'static str = "@membership";
    const CONFIG_KEY: &'static str = "join_request";
}
