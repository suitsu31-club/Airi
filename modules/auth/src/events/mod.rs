//! Apache Iggy events: what `auth` tells other modules, and the actions it
//! records in `base`'s audit log ([`audit`]).
//!
//! wakuwaku does not create the stream or the main topic: list every topic in
//! [`TOPICS`], and `manage-tool iggy provision` creates it.

pub mod audit;
pub mod credential;
pub mod email_code;
pub mod session;
pub mod sign_in;

use base::events::TopicSpec;

/// Every topic of this module, provisioned by `manage-tool`.
pub const TOPICS: &[TopicSpec] = &[
    TopicSpec::of::<session::SessionKey>(3),
    TopicSpec::of::<sign_in::SignInKey>(3),
    TopicSpec::of::<credential::CredentialKey>(3),
    TopicSpec::of::<email_code::EmailCodeKey>(3),
];
