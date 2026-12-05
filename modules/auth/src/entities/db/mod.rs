//! PostgreSQL entities and queries: one submodule per table of the `auth`
//! schema.

pub mod passkey;
pub mod password;
pub mod recovery_code;
pub mod service_account_secret;
pub mod session;
pub mod totp;
pub mod upstream_identity;
pub mod upstream_provider;
