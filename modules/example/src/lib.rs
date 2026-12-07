//! # `example`: a module of your own
//!
//! A worked example of a module added beside Airi's own. It gives each
//! member a number when its account becomes active, tells the member, and
//! lets the member read it. It uses every seam a module of your own has: a
//! table keyed by member ID, a permission and its proof, a member lifecycle
//! event, a notification kind delivered through `notification`, one `api`
//! RPC and one dashboard page.
//!
//! `docs/add-a-module.md` walks through it file by file, and says how to
//! remove it.

#![deny(clippy::unwrap_used)]
#![deny(clippy::expect_used)]
#![deny(clippy::panic)]
#![warn(clippy::arithmetic_side_effects)]

pub mod entities;
pub mod hooks;
pub mod permissions;
pub mod rpc;
pub mod services;
