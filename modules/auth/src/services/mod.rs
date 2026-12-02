//! Business logic: sessions ([`session`]), service-account secrets
//! ([`secret`]), and authenticating a bearer credential with either
//! ([`authenticate`]).

pub mod authenticate;
pub mod secret;
pub mod session;
