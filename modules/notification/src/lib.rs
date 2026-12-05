//! # `notification` — one pipe for every message to a person
//!
//! Modules don't call `notification` to tell someone something: they
//! publish their own events, and a `notification` hook decides which events
//! become notices, of which kind, and for whom. Every notice then goes
//! through [`Deliver`](services::deliver::Deliver):
//!
//! ```text
//! source event ─► hook ─► Deliver<K> ─► per recipient and channel:
//!                           notification.delivery row (unique delivery key)
//!                           ─► render once and store ─► channel ─► done / skipped
//! ```
//!
//! - A **kind** ([`NotificationKind`](services::kind::NotificationKind)) is
//!   a typed notice: its identity, category and default channels, and its
//!   rendered form per channel and locale (askama templates under
//!   `templates/`).
//! - A **channel** ([`Channel`](services::channel::Channel)) reaches a
//!   person; email ([`EmailChannel`](services::email::EmailChannel)), through
//!   `mailer`, and the in-app inbox
//!   ([`InboxChannel`](services::inbox::InboxChannel)) ship here.
//!   `app-server` fixes the set at compile time.
//! - Recipients are `rebac::Subject`s, looked up in `membership` when the
//!   notice is delivered. Each turns channels on or off per category of
//!   kinds ([`PreferenceService`](services::preference::PreferenceService));
//!   mandatory kinds ignore that.
//!
//! ## Module layout
//!
//! - [`entities`] — the `notification.delivery`, `notification.preference`
//!   and `notification.inbox_item` tables.
//! - [`services`] — kinds, channels, the email and inbox channels,
//!   `Deliver`, preferences, the inbox and mail administration.
//! - [`hooks`] — the hooks that turn other modules' events into notices,
//!   and the retention jobs.
//! - [`rpc`] — the `api` services: the caller's own preferences and inbox,
//!   and mail administration.
//! - [`permissions`] — the mail administration permissions.
//! - [`config`] — the email sender and the retention periods.
//! - [`utils`] — locale selection and time conversion.
//!
//! See `README.md` for adding a kind, a channel or a locale.

#![deny(clippy::unwrap_used)]
#![deny(clippy::expect_used)]
#![deny(clippy::panic)]
#![warn(clippy::arithmetic_side_effects)]

pub mod config;
pub mod entities;
pub mod events;
pub mod hooks;
pub mod permissions;
pub mod rpc;
pub mod services;
pub mod utils;
