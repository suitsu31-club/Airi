//! Transport layer: the gRPC services, one submodule per class (`base::rpc`
//! describes the classes).
//!
//! - [`api`] — the services of `app.membership.api`, mounted on the api
//!   listener.

pub mod api;
