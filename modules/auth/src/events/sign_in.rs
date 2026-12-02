//! Topic `auth_sign_in`: what happened while a member signed in.

use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::hash::DefaultHasher;
use uuid::Uuid;
use wakuwaku::iggy::{
    Event, EventAtomicOrdering, EventBody, EventTypeTag, IggySuperPartitionName, NonAssociative,
    PartitionKey,
};

/// Routes events of one member (by its ID) to `auth_sign_in`.
/// `DefaultHasher` is stable while every publisher uses the pinned toolchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SignInKey(pub Uuid);

impl PartitionKey for SignInKey {
    type PartitionMerge = DefaultHasher;
    const SUPER_PARTITION_NAME: IggySuperPartitionName = IggySuperPartitionName("auth_sign_in");
}

/// **Public event**: too many sign-in attempts on an identifier of a member
/// failed, and the identifier is refused every attempt until
/// `locked_until_unix_ms` (`@auth/fail_to_ban`). Not published for an
/// identifier that names no member.
///
/// Published by: `auth` (`SignInService`)
/// Consumed by: `notification` (`NotifySignInLocked`: tells the member)
/// Route: topic `auth_sign_in`, type tag `1`, keyed by [`SignInKey`]
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    RkyvMessageSer,
    RkyvMessageDe,
)]
pub struct IdentifierLocked {
    pub member_id: Uuid,
    pub locked_at_unix_ms: i64,
    pub locked_until_unix_ms: i64,
    /// The client address of the attempt that locked it.
    pub ip: String,
    /// Whether the member is to be told: `@auth/fail_to_ban` has
    /// `notify_member` on, and no other lockout asked for a notice within
    /// its `notify_interval_secs`.
    pub notify_member: bool,
}

impl EventBody for IdentifierLocked {}

impl Event for IdentifierLocked {
    const TYPE_TAG: EventTypeTag = EventTypeTag::new(1);
    type Key = SignInKey;
    type Algebra = NonAssociative;

    fn key(&self) -> SignInKey {
        SignInKey(self.member_id)
    }

    fn atomic_ordering(&self) -> EventAtomicOrdering {
        EventAtomicOrdering::Relaxed
    }
}
