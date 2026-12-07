//! # `mailer`: outbound mail
//!
//! `mailer` owns outbound email: the SMTP senders an operator configures,
//! with their credentials encrypted at rest, and every message accepted for
//! delivery. It is a common module: it depends on `base` only and knows
//! nothing about members. `notification` sends through it.
//!
//! It follows the module layout `base` describes ([`entities`],
//! [`services`], [`events`], [`hooks`], [`rpc`], [`config`], [`utils`]).
//! `README.md` lists its services, events and configuration.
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
pub mod rpc;
pub mod services;
pub mod utils;
