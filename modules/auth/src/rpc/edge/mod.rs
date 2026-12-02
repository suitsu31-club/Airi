//! The `edge` class: the gRPC services of `app.auth.edge`, callable only
//! by the web server (`base::rpc::edge`). Never mount one on the api
//! listener.
//!
//! - [`SignInRpc`] — `SignInService`: the sign-in and step-up flows.
//!
//! A handler reads the visitor's address and user agent with
//! `base::rpc::edge::client`, which also fails the call off the edge
//! listener, then calls the service. The flow decides everything; no
//! handler holds a rule.

mod sign_in;

pub use sign_in::SignInRpc;
