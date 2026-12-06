//! The kinds `notification` delivers for the core modules' events, one
//! submodule each. A hook in [`hooks`](crate::hooks) builds the kind from
//! its source event.

pub mod email_code;
pub mod grant_expiring;
pub mod invitation;
pub mod join_request_decided;
pub mod join_request_submitted;
pub mod membership_expiring;
pub mod password_changed;
pub mod sign_in_locked;
pub mod webhook_endpoint_disabled;
