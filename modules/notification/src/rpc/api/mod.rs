//! The `api` class: the gRPC services of `app.notification.api`.
//!
//! One impl struct per service, each holding its service and the
//! [`PermissionResolver`](membership::services::resolver::PermissionResolver)
//! its guards are proven with:
//!
//! - [`InboxRpc`] — `InboxService`;
//! - [`MailRpc`] — `MailService`;
//! - [`PreferenceRpc`] — `PreferenceService`.
//!
//! The inbox and preference operations act on the caller's own data: a
//! handler proves `IsSelf` on the calling subject, then calls the service.
//! Mail administration needs `notification.mail.read` or
//! `notification.mail.write` on the organization.

mod convert;
mod inbox;
mod mail;
mod preference;

pub use inbox::InboxRpc;
pub use mail::MailRpc;
pub use preference::PreferenceRpc;
