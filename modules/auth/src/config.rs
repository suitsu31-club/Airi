//! Module configuration, stored in `base.module_config` and read through
//! [`ConfigLoader`](base::services::config::ConfigLoader).

use crate::utils::method::SignInMethod;
use base::ModuleConfig;
use base::services::config::ConfigEntry;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Every setting of this module, seeded and edited by `manage-tool`.
pub const CONFIGS: &[ConfigEntry] = &[
    ConfigEntry::of::<SessionConfig>(),
    ConfigEntry::of::<PolicyConfig>(),
    ConfigEntry::of::<FailToBanConfig>(),
    ConfigEntry::of::<PasswordConfig>(),
    ConfigEntry::of::<EmailCodeConfig>(),
    ConfigEntry::of::<UpstreamConfig>(),
];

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

/// `@auth/policy`: who may sign in, and how.
#[derive(Debug, Clone, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct PolicyConfig {
    /// Whether a holder of the root role may authenticate. Checked on every
    /// request of a root holder, so turning it off ends their live sessions
    /// too.
    pub permit_root_sign_in: bool,
    /// The methods the sign-in flow offers, in the order the pages show
    /// them; any other is refused. A sign-in begins with one that isn't
    /// `totp` or `recovery_code`, so at least one of those must be listed.
    pub methods: Vec<SignInMethod>,
    /// Every member needs a second factor: a passkey, or a `totp` or
    /// `recovery_code` on top of another method. One of the three must be
    /// listed in `methods`, or nobody can sign in.
    pub require_second_factor: bool,
    /// IDs of roles whose holders need a second factor even while
    /// `require_second_factor` is off. A role held through a group counts.
    pub second_factor_roles: Vec<Uuid>,
}

impl Default for PolicyConfig {
    fn default() -> Self {
        Self {
            permit_root_sign_in: true,
            methods: SignInMethod::ALL.to_vec(),
            require_second_factor: false,
            second_factor_roles: Vec::new(),
        }
    }
}

impl ModuleConfig for PolicyConfig {
    const CONFIG_PREFIX: &'static str = "@auth";
    const CONFIG_KEY: &'static str = "policy";
}

/// `@auth/fail_to_ban`: how failed sign-in attempts are limited.
///
/// An identifier is what attempts are counted against: the username or
/// address a visitor typed, or the member once a method that needs none
/// (a passkey, an upstream provider, a step-up) identified them. It has
/// `max_failures` failures to spend, regained evenly over `find_time_secs`.
/// The failure that spends the last one locks it for `ban_time_secs`:
/// every attempt on it is refused until then, whether or not it names a
/// member, so a lock tells a visitor nothing. A completed sign-in gives
/// the failures back.
///
/// Separately, one client address (a /64 for IPv6) may begin flows and try
/// credentials `ip_max_attempts` times, regained evenly over
/// `ip_find_time_secs`.
///
/// A count or duration of `0` behaves as `1`.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct FailToBanConfig {
    /// `false`: nothing is counted, limited or locked.
    pub enabled: bool,
    /// Failures on one identifier that lock it.
    pub max_failures: u32,
    /// Seconds over which an identifier regains its failures.
    pub find_time_secs: u64,
    /// Seconds an identifier stays locked.
    pub ban_time_secs: u64,
    /// Attempts one client address may make.
    pub ip_max_attempts: u32,
    /// Seconds over which a client address regains its attempts.
    pub ip_find_time_secs: u64,
    /// Tell the member by a notice when an identifier of theirs is locked.
    pub notify_member: bool,
    /// The least seconds between two such notices to one member, so
    /// whoever keeps an identifier locked can't flood its mailbox. `0`:
    /// a notice for every lock.
    pub notify_interval_secs: u64,
}

impl Default for FailToBanConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_failures: 5,
            // 10 minutes.
            find_time_secs: 600,
            // 15 minutes.
            ban_time_secs: 900,
            ip_max_attempts: 30,
            ip_find_time_secs: 60,
            notify_member: true,
            // 1 day.
            notify_interval_secs: 86_400,
        }
    }
}

impl ModuleConfig for FailToBanConfig {
    const CONFIG_PREFIX: &'static str = "@auth";
    const CONFIG_KEY: &'static str = "fail_to_ban";
}

/// `@auth/password`: the rule new passwords follow, and how they are
/// hashed.
///
/// Passwords are hashed with Argon2id; the defaults are OWASP's minimum
/// (19 MiB, 2 passes, 1 lane). A stored hash keeps the parameters it was
/// made with, so changing them affects new passwords at once, and every
/// other password at its member's next sign-in, which rewrites its hash.
/// Parameters Argon2 refuses (`memory_kib` under `8 * parallelism`, a `0`)
/// fail every password operation until fixed.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct PasswordConfig {
    /// The fewest characters a new password may have. Passwords already
    /// set keep working when it grows. At most 256, the most a password
    /// may have.
    pub min_length: u32,
    /// Argon2 memory cost, in KiB.
    pub memory_kib: u32,
    /// Argon2 time cost: passes over the memory.
    pub iterations: u32,
    /// Argon2 lanes.
    pub parallelism: u32,
}

impl Default for PasswordConfig {
    fn default() -> Self {
        Self {
            min_length: 12,
            memory_kib: 19_456,
            iterations: 2,
            parallelism: 1,
        }
    }
}

impl ModuleConfig for PasswordConfig {
    const CONFIG_PREFIX: &'static str = "@auth";
    const CONFIG_KEY: &'static str = "password";
}

/// `@auth/email_code`: how often codes may be mailed, and how many tries
/// one takes. A code (and the link mailed with it) signs in through the
/// `email_code` and `magic_link` methods, or verifies a contact address.
///
/// Codes are offered whatever `@mailer/transport` is: in `mocked` mode
/// none arrives, so remove `email_code` and `magic_link` from
/// `@auth/policy` `methods` until a transport delivers mail.
///
/// One identifier may be sent `max_requests` codes, regained evenly over
/// `request_window_secs`. An identifier is what a visitor typed, the
/// member of a step-up, a contact address being verified, and the member
/// verifying it; an address typed to sign in and the same address being
/// verified are one identifier. A sign-in's client address (a /64 for
/// IPv6) may also ask for `ip_max_requests`, regained evenly over
/// `ip_request_window_secs`. A count or duration of `0` behaves as `1`.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct EmailCodeConfig {
    /// Tries one mailed code takes; the try past them uses it up. Each
    /// wrong one in a sign-in is also a failed attempt
    /// (`@auth/fail_to_ban`), so keep it under `max_failures`.
    pub max_attempts: u32,
    /// Codes one identifier or contact address may be sent.
    pub max_requests: u32,
    /// Seconds over which an identifier regains its codes.
    pub request_window_secs: u64,
    /// Codes one client address may ask for.
    pub ip_max_requests: u32,
    /// Seconds over which a client address regains its codes.
    pub ip_request_window_secs: u64,
}

impl Default for EmailCodeConfig {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            max_requests: 5,
            // 1 hour.
            request_window_secs: 3_600,
            ip_max_requests: 20,
            // 1 hour.
            ip_request_window_secs: 3_600,
        }
    }
}

impl ModuleConfig for EmailCodeConfig {
    const CONFIG_PREFIX: &'static str = "@auth";
    const CONFIG_KEY: &'static str = "email_code";
}

/// `@auth/upstream`: where upstream providers send the browser back.
///
/// The providers themselves are rows an administrator manages
/// (`app.auth.api.UpstreamProviderService`), not settings.
#[derive(Debug, Clone, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct UpstreamConfig {
    /// The redirection URI registered with every provider: the public
    /// `http` listener's `/upstream/callback`, as browsers reach it. Its host
    /// must be `@base/site_metadata`'s `web_origin` host, so the browser
    /// sends the cookie that binds an authorization to it there (a reverse
    /// proxy routes the path to the listener); an authorization refuses to
    /// begin otherwise. Changing it strands the authorizations in progress.
    pub redirect_uri: String,
}

impl Default for UpstreamConfig {
    fn default() -> Self {
        Self {
            // The default `HTTP_LISTEN` port on the development machine,
            // the host of the default `web_origin`.
            redirect_uri: "http://localhost:8000/upstream/callback".to_owned(),
        }
    }
}

impl ModuleConfig for UpstreamConfig {
    const CONFIG_PREFIX: &'static str = "@auth";
    const CONFIG_KEY: &'static str = "upstream";
}
