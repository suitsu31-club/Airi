//! # `connection`: applications and the protocols they speak
//!
//! `connection` owns the applications members sign in to (the registry of
//! OIDC clients and their secrets) and the protocol endpoints that serve
//! them. Who may use an application is its access rule in `membership`,
//! which this module creates and deletes with the application.
//!
//! ## Layout
//!
//! - [`entities`]: the `connection.*` tables ([`entities::db`]) and the
//!   Redis state ([`entities::redis`]).
//! - [`services`]: the registry and the protocol logic, as `Processor`s.
//! - [`rpc`]: the gRPC services (`api`) and the public HTTP endpoints an
//!   external specification defines.
//! - [`events`]: what changed in the registry, for other modules.
//! - [`hooks`]: background jobs.
//! - [`config`]: the module's settings.
//! - [`permissions`]: the permissions this module checks.
//! - [`utils`]: tokens and time helpers.
//!
//! Calls go one way: `connection` calls `membership` and `auth`, never the
//! reverse.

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
