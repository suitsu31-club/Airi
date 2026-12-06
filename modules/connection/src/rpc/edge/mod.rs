//! The `edge` class: the gRPC services of `app.connection.edge`, callable
//! only by the web server (`base::rpc::edge`). Never mount one on the api
//! listener.
//!
//! - [`AuthorizationEdgeRpc`] — `AuthorizationService`: the pages of an
//!   authorization request.
//! - [`LogoutEdgeRpc`] — `LogoutService`: the sign-out confirmation page.
//!
//! Nothing here holds a rule.

mod authorization;
mod logout;

pub use authorization::AuthorizationEdgeRpc;
pub use logout::LogoutEdgeRpc;
