//! Topic `auth_session`: sessions that ended.

use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::hash::DefaultHasher;
use uuid::Uuid;
use wakuwaku::iggy::{
    Event, EventAtomicOrdering, EventBody, EventTypeTag, IggySuperPartitionName, NonAssociative,
    PartitionKey,
};

/// Routes events of one session (by its ID) to `auth_session`.
/// `DefaultHasher` is stable while every publisher uses the pinned toolchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SessionKey(pub Uuid);

impl PartitionKey for SessionKey {
    type PartitionMerge = DefaultHasher;
    const SUPER_PARTITION_NAME: IggySuperPartitionName = IggySuperPartitionName("auth_session");
}

/// Why a session ended.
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
pub enum RevocationReason {
    /// The member signed out, or ended it from another session.
    ByMember,
    /// An administrator ended every session of the member.
    ByAdministrator,
    /// The member was suspended.
    MemberSuspended,
    /// The member was deleted.
    MemberDeleted,
    /// Its idle or absolute lifetime ran out; the cleanup job deleted it.
    Expired,
    /// Its member set a password in another session.
    PasswordChanged,
}

/// **Public event**: a session ended; its token no longer authenticates.
///
/// Published by: `auth` (`SessionService`)
/// Consumed by: `connection` (`BackChannelLogoutHook`: back-channel logout
/// tokens); its token grants end with the session through ON DELETE
/// CASCADE
/// Route: topic `auth_session`, type tag `1`, keyed by [`SessionKey`]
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
pub struct SessionRevoked {
    pub session_id: Uuid,
    pub member_id: Uuid,
    pub reason: RevocationReason,
}

impl EventBody for SessionRevoked {}

impl Event for SessionRevoked {
    const TYPE_TAG: EventTypeTag = EventTypeTag::new(1);
    type Key = SessionKey;
    type Algebra = NonAssociative;

    fn key(&self) -> SessionKey {
        SessionKey(self.session_id)
    }

    fn atomic_ordering(&self) -> EventAtomicOrdering {
        EventAtomicOrdering::Relaxed
    }
}
