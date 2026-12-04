//! Transport edge: the gRPC services of `app.connection.*`, and the public
//! HTTP endpoints OIDC defines.
//!
//! | Class  | Proto                    | Module   | Callable by                                     |
//! |--------|--------------------------|----------|-------------------------------------------------|
//! | `api`  | `proto/connection/api/`  | [`api`]  | any authenticated caller, guarded by permission |
//! | `edge` | `proto/connection/edge/` | [`edge`] | the web server only (`base::rpc::edge`)         |
//! | `http` | none                     | [`http`] | anyone, on the public HTTP listener             |
//!
//! Handlers are thin adapters: decode, prove the guard, call a service,
//! encode.

pub mod api;
pub mod edge;
pub mod http;
