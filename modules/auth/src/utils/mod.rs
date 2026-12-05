//! Small, dependency-light helpers: bearer tokens and their hashes
//! ([`token`]), authentication methods and the factors they count for
//! ([`method`]), the secret name rule ([`name`]), password hashing and the
//! password rule ([`password`]), TOTP codes ([`totp`]), recovery codes
//! ([`recovery_code`]), email codes and their links ([`email_code`]), where
//! a sign-in may return to ([`return_target`]), time conversion
//! ([`time`]), and the I/O-free parts of upstream providers: settings
//! rules, PKCE and ID token checks ([`upstream`]).

pub mod email_code;
pub mod method;
pub mod name;
pub mod password;
pub mod recovery_code;
pub mod return_target;
pub mod time;
pub mod token;
pub mod totp;
pub mod upstream;
