//! # `auth` — how a subject proves who it is
//!
//! - **sessions**: a signed-in browser holds a session token; `auth` stores
//!   its hash, ends the session when it runs out or its member is
//!   suspended or deleted, and announces every session that ended;
//! - **service-account secrets**: a service account holds named secrets,
//!   each with an optional expiry, rotated with an overlap.
//!
//! ## Module layout
//!
//! - [`entities`] — the `auth` tables ([`entities::db`]) and the credential
//!   caches ([`entities::redis`]).
//! - [`services`] — the operations.
//! - [`rpc`] — the gRPC services.
//! - [`events`] — sessions that ended, for other modules.
//! - [`hooks`] — the reaction to the member lifecycle, and the cleanup job.
//! - [`config`] — session lifetimes.
//! - [`permissions`] — the permissions this module checks.
//! - [`utils`] — tokens, method names and time conversion.
//!
//! See `AGENTS.md` at the workspace root for the full authoring guide.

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
