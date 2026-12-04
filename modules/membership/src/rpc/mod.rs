//! Transport layer: the gRPC services, one submodule per class (`base::rpc`
//! describes the classes).
//!
//! - [`api`] — the services of `app.membership.api`, mounted on the api
//!   listener.
//! - [`edge`] — the services of `app.membership.edge`, mounted on the edge
//!   listener.

pub mod api;
pub mod edge;
