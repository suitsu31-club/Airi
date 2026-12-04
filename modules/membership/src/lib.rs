//! # `membership` — the directory and access control
//!
//! Who exists and what they may do:
//!
//! - **members** (people, under `/u/{username}`) and **service accounts**
//!   (machines, under `/b/{username}`), both **subjects**, with their
//!   lifecycle: invitation, suspension, a restorable deletion and the purge
//!   that follows it;
//! - **invitations**, individual (for one person) or public (a link that
//!   lets anyone join a group), as the site's register mode allows, and the
//!   tree of who invited whom;
//! - **groups**, a forest at most 7 levels deep; a member of a group counts
//!   as a member of every group above it;
//! - **join requests**: a member asks to join a group that accepts them,
//!   and someone who may add members to it approves or rejects;
//! - **roles** (named sets of [`permissions`]) and **grants** of roles to
//!   subjects and groups, each with an optional validity window;
//! - **access rules**: who may use a resource another module owns (an
//!   application, say), decided by `CheckAccess` for that module;
//! - the [`PermissionResolver`](services::resolver::PermissionResolver), the
//!   `rebac::Resolver` every module's permission checks go through, with
//!   effective permissions cached in Redis and dropped after each write that
//!   can change them.
//!
//! ## Module layout
//!
//! - [`entities`] — the `membership` tables and their queries
//!   ([`entities::db`]), and the permission caches ([`entities::redis`]).
//! - [`services`] — the operations, guarded by `rebac` proofs, and the
//!   unguarded services other modules call:
//!   [`MembershipQueryService`](services::query::MembershipQueryService) to
//!   read the directory, and
//!   [`ResourceAccessService`](services::access_rule::ResourceAccessService)
//!   for the access rules of their resources.
//! - [`rpc`] — the gRPC services.
//! - [`events`] — what changed, for other modules.
//! - [`hooks`] — the expiry, purge and join-request jobs.
//! - [`config`] — the purge delay, invitations' enrolment window and
//!   attempt limit, and join requests' expiry, retention and limit.
//! - [`permissions`] — the permissions this module checks.
//! - [`utils`] — text rules (usernames, display names) and time conversion.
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
