//! Transport edge: the gRPC services of `app.auth.api` ([`api`]) and of
//! `app.auth.edge` ([`edge`]), and the layer that authenticates every call
//! on both listeners ([`interceptor`]).

pub mod api;
pub mod edge;
pub mod interceptor;
