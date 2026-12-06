//! Apache Iggy events: what changed in the application registry, and what
//! happened to webhook endpoints, for other modules.
//!
//! One topic per application ([`application`]) and one per webhook endpoint
//! ([`webhook`]). Services publish after the transaction that made the
//! change committed, so an event never announces a change that was rolled
//! back.
//!
//! wakuwaku does not create the stream or the main topic: list every topic in
//! [`TOPICS`], and `manage-tool iggy provision` creates it.

pub mod application;
pub mod audit;
pub mod webhook;

use base::events::TopicSpec;

/// Every topic of this module, provisioned by `manage-tool`.
pub const TOPICS: &[TopicSpec] = &[
    TopicSpec::of::<application::ApplicationKey>(3),
    TopicSpec::of::<webhook::WebhookEndpointKey>(3),
];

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
