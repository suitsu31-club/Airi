//! The `api` class: the gRPC services of `app.connection.api`.
//!
//! - [`ApplicationRpc`]: `ApplicationService` and `ClientSecretService`.
//!
//! Every handler runs the sequence of `membership`'s: `base::rpc::caller`,
//! decode, [`base::rpc::guard`], then the service.

mod application;
mod convert;

pub use application::ApplicationRpc;
