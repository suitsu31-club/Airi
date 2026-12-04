//! The `api` class: the gRPC services of `app.auth.api`.
//!
//! One impl struct per service, each holding its service and the
//! [`PermissionResolver`](membership::services::resolver::PermissionResolver)
//! its guards are proven with:
//!
//! - [`SessionRpc`] — `SessionService`;
//! - [`ServiceAccountSecretRpc`] — `ServiceAccountSecretService`;
//! - [`PasskeyRpc`] — `PasskeyService`.
//!
//! Every handler runs the sequence of `membership`'s: `base::rpc::caller`,
//! decode, [`base::rpc::guard`], then the service.

pub(crate) mod convert;
mod passkey;
mod service_account_secret;
mod session;

pub use passkey::PasskeyRpc;
pub use service_account_secret::ServiceAccountSecretRpc;
pub use session::SessionRpc;
