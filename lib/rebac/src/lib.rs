//! # `rebac` — the permission contract
//!
//! Who may do what is decided once, at the edge, and carried into the
//! service as a proof:
//!
//! - a [`Caller`] is the authenticated subject behind a request. Only the
//!   authentication path (`auth`'s `Authenticator`) mints one; handlers
//!   read it from the request extensions;
//! - a [`Permission`] is a unit type naming one kind of check, with its
//!   [`Scope`] and [`Access`];
//! - an [`Object`] is what the check is about, seen by the resolver as a
//!   [`Target`];
//! - [`Can<P, O, R>`](Can) holds when the [`Resolver`] `R` allows the
//!   caller `P` on the object; [`IsSelf`] holds when the object is the
//!   caller; [`AuthenticatedWithin`] holds when the caller authenticated
//!   recently enough (step-up).
//!
//! A guarded service operation takes
//! `Proven<Action<O>, Can<P, O, R>>`, so it can't be called without the
//! check. A handler gets the caller, proves, then calls:
//!
//! ```ignore
//! use rebac::{Action, Can, Organization};
//! use wakuwaku::proof::{CheckOrder, prove};
//!
//! let caller = base::rpc::caller(&request)?;
//! let guard = prove::<_, Can<WriteMembers, Organization, PermissionResolver>>(
//!     Action::new(caller, Organization),
//!     &resolver,
//!     CheckOrder::Sequential,
//! )
//! .await
//! .map_err(base::Error::from)?;
//! members.process(CreateMember { guard, draft }).await?;
//! ```
//!
//! Combine rules with [`wakuwaku::proof::And`] and [`wakuwaku::proof::Or`]
//! (`Or<IsSelf<R>, Can<P, O, R>>`: the caller itself, or anyone holding
//! `P`). Every predicate of one rule uses the same resolver as context.
//!
//! A proof is a snapshot: it says the check held when it ran. An operation
//! that runs long, or acts again later, checks again.
//!
//! Without a proof, a guarded operation doesn't compile, whether it is
//! given a bare [`Action`]:
//!
//! ```compile_fail
//! use rebac::{Action, Caller, Can, Organization, Permission, Resolver};
//! use wakuwaku::proof::Proven;
//!
//! fn guarded<P: Permission, R: Resolver>(
//!     _: Proven<Action<Organization>, Can<P, Organization, R>>,
//! ) {
//! }
//!
//! fn handler<P: Permission, R: Resolver>(caller: Caller) {
//!     guarded::<P, R>(Action::new(caller, Organization));
//! }
//! ```
//!
//! or a bare [`Caller`]:
//!
//! ```compile_fail
//! use rebac::{Action, Caller, Can, Organization, Permission, Resolver};
//! use wakuwaku::proof::Proven;
//!
//! fn guarded<P: Permission, R: Resolver>(
//!     _: Proven<Action<Organization>, Can<P, Organization, R>>,
//! ) {
//! }
//!
//! fn handler<P: Permission, R: Resolver>(caller: Caller) {
//!     guarded::<P, R>(caller);
//! }
//! ```

#![deny(clippy::unwrap_used)]
#![deny(clippy::expect_used)]
#![deny(clippy::panic)]
#![warn(clippy::arithmetic_side_effects)]

pub mod caller;
pub mod can;
pub mod permission;
pub mod resolver;
pub mod target;

pub use caller::{AuthMethod, Caller, Subject};
pub use can::{Action, AuthenticatedWithin, Can, IsSelf, NOT_SELF, STALE_AUTHENTICATION};
pub use permission::{Access, BuiltinRole, Permission, PermissionSpec, Scope};
pub use resolver::Resolver;
pub use target::{Object, Organization, Target};
