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
//!   codes that verify the caller's contact addresses;
//! - [`UpstreamIdentityRpc`] — `UpstreamIdentityService`: the caller's
//!   linked upstream accounts;
//! - [`UpstreamProviderRpc`] — `UpstreamProviderService`: the upstream
//!   providers, for administrators;
//! - [`AuditRpc`] — `AuditService`: the audit log, and the caller's own
//!   activity;
//! - [`EnrolmentLinkRpc`] — `EnrolmentLinkService`: links for invited
//!   members to enrol their first credential;
//! - [`SignInSettingsRpc`] — `SignInSettingsService`: the sign-in policy
//!   and session lifetimes.
//!
//! Every handler runs the sequence of `membership`'s: `base::rpc::caller`,
//! decode, [`base::rpc::guard`], then the service.

mod audit;
mod contact_verification;
pub(crate) mod convert;
mod enrolment_link;
mod passkey;
mod password;
mod service_account_secret;
mod session;
mod sign_in_settings;
mod totp;
mod upstream_identity;
mod upstream_provider;

pub use audit::AuditRpc;
pub use contact_verification::ContactVerificationRpc;
pub use enrolment_link::EnrolmentLinkRpc;
pub use passkey::PasskeyRpc;
pub use password::PasswordRpc;
pub use service_account_secret::ServiceAccountSecretRpc;
pub use session::SessionRpc;
pub use sign_in_settings::SignInSettingsRpc;
pub use totp::TotpRpc;
pub use upstream_identity::UpstreamIdentityRpc;
pub use upstream_provider::UpstreamProviderRpc;
