//! The `edge` class: the gRPC services of `app.connection.edge`, callable
//! only by the web server (`base::rpc::edge`). Never mount one on the api
//! listener.
//!
//! - [`AuthorizationEdgeRpc`] — `AuthorizationService`: the pages of an
//!   authorization request.
//!
//! Nothing here holds a rule.

mod authorization;

pub use authorization::AuthorizationEdgeRpc;
