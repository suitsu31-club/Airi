//! Transport edge: the gRPC services of `app.auth.api` ([`api`]), and the
//! layer that authenticates every call on both listeners ([`interceptor`]).

pub mod api;
pub mod interceptor;
