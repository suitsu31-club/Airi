//! Apache Iggy events: what changed in the directory, for other modules.
//!
//! One topic per thing whose events must stay in order: a member
//! ([`member`]), a service account ([`service_account`]), a group
//! ([`group`]), a grant ([`grant`]) and an invitation ([`invitation`]).
//! Services publish after the transaction that made the change committed,
//! so an event never announces a change that was rolled back. Times are
//! Unix milliseconds.
//!
//! wakuwaku does not create the stream or the main topic: list every topic in
//! [`TOPICS`], and `manage-tool iggy provision` creates it.

pub mod grant;
pub mod group;
pub mod invitation;
pub mod member;
pub mod service_account;

use base::events::TopicSpec;
use kanau::{RkyvMessageDe, RkyvMessageSer};
use uuid::Uuid;

/// Every topic of this module, provisioned by `manage-tool`.
pub const TOPICS: &[TopicSpec] = &[
    TopicSpec::of::<member::MemberKey>(3),
    TopicSpec::of::<service_account::ServiceAccountKey>(3),
    TopicSpec::of::<group::GroupKey>(3),
    TopicSpec::of::<grant::GrantKey>(3),
    TopicSpec::of::<invitation::InvitationKey>(3),
];

/// A member or a service account, in an event.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    RkyvMessageSer,
    RkyvMessageDe,
)]
pub enum EventSubject {
    Member(Uuid),
    ServiceAccount(Uuid),
}

impl From<rebac::Subject> for EventSubject {
    fn from(value: rebac::Subject) -> Self {
        match value {
            rebac::Subject::Member(id) => Self::Member(id),
            rebac::Subject::ServiceAccount(id) => Self::ServiceAccount(id),
        }
    }
}

impl From<EventSubject> for rebac::Subject {
    fn from(value: EventSubject) -> Self {
        match value {
            EventSubject::Member(id) => Self::Member(id),
            EventSubject::ServiceAccount(id) => Self::ServiceAccount(id),
        }
    }
}

/// Why a membership or a grant is gone.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    RkyvMessageSer,
    RkyvMessageDe,
)]
pub enum RemovalReason {
    /// An administrator or maintainer revoked the grant.
    Revoked,
    /// Its validity window closed; the expiry job deleted it.
    Expired,
    /// Its role was deleted.
    RoleDeleted,
    /// The subject was removed from the group.
    Removed,
}

/// Implements [`EventBody`](wakuwaku::iggy::EventBody) and
/// [`Event`](wakuwaku::iggy::Event) for an event of the topic of `$key`,
/// keyed by its field `$id`, with relaxed ordering and no algebra.
macro_rules! event {
    ($event:ty, $tag:literal, $key:ident, $id:ident) => {
        impl wakuwaku::iggy::EventBody for $event {}

        impl wakuwaku::iggy::Event for $event {
            const TYPE_TAG: wakuwaku::iggy::EventTypeTag = wakuwaku::iggy::EventTypeTag::new($tag);
            type Key = $key;
            type Algebra = wakuwaku::iggy::NonAssociative;

            fn key(&self) -> $key {
                $key(self.$id)
            }

            fn atomic_ordering(&self) -> wakuwaku::iggy::EventAtomicOrdering {
                wakuwaku::iggy::EventAtomicOrdering::Relaxed
            }
        }
    };
}

use event;
