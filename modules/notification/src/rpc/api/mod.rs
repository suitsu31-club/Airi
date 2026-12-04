//! The `api` class: the gRPC services of `app.notification.api`.
//!
//! One impl struct per service, each holding its service and the
//! [`PermissionResolver`](membership::services::resolver::PermissionResolver)
//! its guards are proven with:
//!
//! - [`InboxRpc`] — `InboxService`;
//! - [`PreferenceRpc`] — `PreferenceService`.
//!
//! Every operation acts on the caller's own data: a handler proves
//! `IsSelf` on the calling subject, then calls the service.

mod convert;
mod inbox;
mod preference;

pub use inbox::InboxRpc;
pub use preference::PreferenceRpc;
