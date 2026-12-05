//! The `api` class: the gRPC services of `app.auth.api`.
//!
//! One impl struct per service, each holding its service and the
//! [`PermissionResolver`](membership::services::resolver::PermissionResolver)
//! its guards are proven with:
//!
//! - [`SessionRpc`] — `SessionService`;
//! - [`ServiceAccountSecretRpc`] — `ServiceAccountSecretService`;
//! - [`PasskeyRpc`] — `PasskeyService`;
//! - [`PasswordRpc`] — `PasswordService`;
//! - [`TotpRpc`] — `TotpService`: TOTP and recovery codes;
//! - [`ContactVerificationRpc`] — `ContactVerificationService`: mailed
//!   codes that verify the caller's contact addresses.
//!
//! Every handler runs the sequence of `membership`'s: `base::rpc::caller`,
//! decode, [`base::rpc::guard`], then the service.

mod contact_verification;
pub(crate) mod convert;
mod passkey;
mod password;
mod service_account_secret;
mod session;
mod totp;

pub use contact_verification::ContactVerificationRpc;
pub use passkey::PasskeyRpc;
pub use password::PasswordRpc;
pub use service_account_secret::ServiceAccountSecretRpc;
pub use session::SessionRpc;
pub use totp::TotpRpc;
