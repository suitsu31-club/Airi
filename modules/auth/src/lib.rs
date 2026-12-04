//! # `auth` — how a subject proves who it is
//!
//! - **sessions**: a signed-in browser holds a session token; `auth` stores
//!   its hash, ends the session when it runs out or its member is
//!   suspended or deleted, and announces every session that ended;
//! - **the sign-in flow**: a visitor becomes a session only through
//!   [`SignInService`](services::sign_in::SignInService), which holds the
//!   policy (enabled methods, second factor), limits and locks failed
//!   attempts, and re-authenticates a session for a step-up;
//! - **passkeys**: a member registers WebAuthn passkeys
//!   ([`PasskeyService`](services::passkey::PasskeyService)) and signs in
//!   with one, without typing an identifier;
//! - **service-account secrets**: a service account holds named secrets,
//!   each with an optional expiry, rotated with an overlap;
//! - **the Caller layer**: [`AuthLayer`](rpc::interceptor::AuthLayer)
//!   authenticates every gRPC call with either credential and mints the
//!   `rebac::Caller` handlers read.
//!
//! ## Module layout
//!
//! - [`entities`] — the `auth` tables ([`entities::db`]), the credential
//!   caches, the sign-in flow's state and the passkey ceremonies
//!   ([`entities::redis`]).
//! - [`services`] — the operations, and the
//!   [`Authenticator`](services::authenticate::Authenticator).
//! - [`rpc`] — the gRPC services of both classes and the Caller layer.
//! - [`events`] — sessions that ended and identifiers that were locked,
//!   for other modules.
//! - [`hooks`] — the reaction to the member lifecycle, and the cleanup job.
//! - [`config`] — session lifetimes, the sign-in policy, and the limits on
//!   failed attempts.
//! - [`permissions`] — the permissions this module checks.
//! - [`utils`] — tokens, methods and their factors, credential names,
//!   return targets, and time conversion.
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
