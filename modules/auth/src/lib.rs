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
//! - **passwords**: a member sets an Argon2id-hashed password
//!   ([`PasswordService`](services::password::PasswordService)), which ends
//!   its other sessions and is announced; the hash follows the configured
//!   parameters at the next sign-in;
//! - **TOTP and recovery codes**: second factors a member enrols and
//!   regenerates ([`TotpService`](services::totp::TotpService)); a TOTP
//!   code or a recovery code works once;
//! - **email codes**: a code and a link mailed to a member
//!   ([`EmailCodeService`](services::email_code::EmailCodeService)) sign
//!   it in, as one factor, and reset a forgotten password that way; a
//!   link opened in another browser asks to confirm first; a code mailed to
//!   an unverified contact address verifies it;
//! - **service-account secrets**: a service account holds named secrets,
//!   each with an optional expiry, rotated with an overlap;
//! - **the Caller layer**: [`AuthLayer`](rpc::interceptor::AuthLayer)
//!   authenticates every gRPC call with either credential and mints the
//!   `rebac::Caller` handlers read.
//!
//! ## Module layout
//!
//! - [`entities`] — the `auth` tables ([`entities::db`]), the credential
//!   caches, the sign-in flow's state, the passkey ceremonies, the TOTP
//!   enrolments and the mailed codes ([`entities::redis`]).
//! - [`services`] — the operations, and the
//!   [`Authenticator`](services::authenticate::Authenticator).
//! - [`rpc`] — the gRPC services of both classes and the Caller layer.
//! - [`events`] — sessions that ended, identifiers that were locked,
//!   passwords that were set and codes to mail, for other modules.
//! - [`hooks`] — the reaction to the member lifecycle, and the cleanup job.
//! - [`config`] — session lifetimes, the sign-in policy, the limits on
//!   failed attempts, the password rule and hashing cost, and the limits on
//!   mailed codes.
//! - [`permissions`] — the permissions this module checks.
//! - [`utils`] — tokens, methods and their factors, credential names,
//!   passwords, TOTP, recovery and email codes, return targets, and time
//!   conversion.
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
