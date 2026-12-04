//! Topic `auth_credential`: changes to the credentials a member signs in
//! with.

use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::hash::DefaultHasher;
use uuid::Uuid;
use wakuwaku::iggy::{
    Event, EventAtomicOrdering, EventBody, EventTypeTag, IggySuperPartitionName, NonAssociative,
    PartitionKey,
};

/// Routes events of one member (by its ID) to `auth_credential`.
/// `DefaultHasher` is stable while every publisher uses the pinned toolchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CredentialKey(pub Uuid);

impl PartitionKey for CredentialKey {
    type PartitionMerge = DefaultHasher;
    const SUPER_PARTITION_NAME: IggySuperPartitionName = IggySuperPartitionName("auth_credential");
}

/// **Public event**: a member set a password, the first or a new one. Every
/// other session of the member has ended by the time it is published.
///
/// Published by: `auth` (`PasswordService`)
/// Consumed by: `notification` (`NotifyPasswordChanged`: tells the member)
/// Route: topic `auth_credential`, type tag `1`, keyed by [`CredentialKey`]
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
pub struct PasswordChanged {
    pub member_id: Uuid,
    pub changed_at_unix_ms: i64,
    /// How many other sessions of the member it ended.
    pub sessions_ended: u64,
}

impl EventBody for PasswordChanged {}

impl Event for PasswordChanged {
    const TYPE_TAG: EventTypeTag = EventTypeTag::new(1);
    type Key = CredentialKey;
    type Algebra = NonAssociative;

    fn key(&self) -> CredentialKey {
        CredentialKey(self.member_id)
    }

    fn atomic_ordering(&self) -> EventAtomicOrdering {
        EventAtomicOrdering::Relaxed
    }
}
