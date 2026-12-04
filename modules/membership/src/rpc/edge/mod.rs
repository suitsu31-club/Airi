//! The `edge` class: the gRPC services of `app.membership.edge`, callable
//! only by the web server (`base::rpc::edge`). Never mount one on the api
//! listener.
//!
//! - [`InvitationEdgeRpc`] — `InvitationService`: inspecting and redeeming
//!   an invitation.
//!
//! A handler reads the visitor's address with `base::rpc::edge::client`,
//! which also fails the call off the edge listener, then calls the
//! service. Nothing here holds a rule.

mod invitation;

pub use invitation::InvitationEdgeRpc;
