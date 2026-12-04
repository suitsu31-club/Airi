//! Transport edge: the gRPC services of `app.auth.api` ([`api`]) and of
//! `app.auth.edge` ([`edge`]), the layer that authenticates every call
//! on both listeners ([`interceptor`]), and the session cookie the public
//! HTTP endpoints read ([`http`]).

pub mod api;
pub mod edge;
pub mod http;
pub mod interceptor;
