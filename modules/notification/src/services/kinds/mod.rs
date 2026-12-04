//! The kinds `notification` delivers for the core modules' events, one
//! submodule each. A hook in [`hooks`](crate::hooks) builds the kind from
//! its source event.

pub mod invitation;
pub mod sign_in_locked;
