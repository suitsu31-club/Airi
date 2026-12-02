//! The `api` class: the gRPC services of `app.auth.api`.
//!
//! One impl struct per service, each holding its service and the
//! [`PermissionResolver`](membership::services::resolver::PermissionResolver)
//! its guards are proven with:
//!
//! - [`SessionRpc`] — `SessionService`.
//!
//! Every handler runs the sequence of `membership`'s: `base::rpc::caller`,
//! decode, [`base::rpc::guard`], then the service.

mod convert;
mod session;

pub use session::SessionRpc;
