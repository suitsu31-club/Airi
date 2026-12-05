//! Topic `auth_email_code`: codes to mail.

use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::fmt::{self, Debug, Formatter};
use std::hash::DefaultHasher;
use uuid::Uuid;
use wakuwaku::iggy::{
    Event, EventAtomicOrdering, EventBody, EventTypeTag, IggySuperPartitionName, NonAssociative,
    PartitionKey,
};

/// Routes events of one member (by its ID) to `auth_email_code`.
/// `DefaultHasher` is stable while every publisher uses the pinned toolchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EmailCodeKey(pub Uuid);

impl PartitionKey for EmailCodeKey {
    type PartitionMerge = DefaultHasher;
    const SUPER_PARTITION_NAME: IggySuperPartitionName = IggySuperPartitionName("auth_email_code");
}

/// What a code proves.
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
pub enum EmailCodePurpose {
    /// Signing in: the `email_code` or `magic_link` method of a sign-in
    /// flow, also how a forgotten password is reset.
    SignIn,
    /// A signed-in member proving who they are again.
    StepUp,
    /// The member owns `address`, which becomes verified.
    ContactVerification,
}

/// **Public event**: mail a code, and a link that does the same, to a
/// member. Carries both secrets: whoever reads the topic can use them until
/// they expire, which `notification` accepts for its own store (#12).
///
/// Published by: `auth` (`EmailCodeService`)
/// Consumed by: `notification` (`NotifyEmailCodeIssued`: mails them)
/// Route: topic `auth_email_code`, type tag `1`, keyed by [`EmailCodeKey`]
#[derive(
    Clone,
    PartialEq,
    Eq,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    RkyvMessageSer,
    RkyvMessageDe,
)]
pub struct EmailCodeIssued {
    /// One per code: asking again issues another.
    pub issue_id: Uuid,
    pub member_id: Uuid,
    pub purpose: EmailCodePurpose,
    /// The code to type; `None` when the flow doesn't offer `email_code`.
    pub code: Option<String>,
    /// A page of the web frontend that holds the link's token; `None` when
    /// the flow doesn't offer `magic_link`.
    pub link: Option<String>,
    /// Where to send it, unverified: set for a contact verification only.
    /// `None` sends to the member's notification addresses, which are
    /// verified.
    pub address: Option<String>,
    /// When the code and the link stop working.
    pub expires_at_unix_ms: i64,
}

/// Leaves out the code, the link and the address.
impl Debug for EmailCodeIssued {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("EmailCodeIssued")
            .field("issue_id", &self.issue_id)
            .field("member_id", &self.member_id)
            .field("purpose", &self.purpose)
            .field("expires_at_unix_ms", &self.expires_at_unix_ms)
            .finish_non_exhaustive()
    }
}

impl EventBody for EmailCodeIssued {}

impl Event for EmailCodeIssued {
    const TYPE_TAG: EventTypeTag = EventTypeTag::new(1);
    type Key = EmailCodeKey;
    type Algebra = NonAssociative;

    fn key(&self) -> EmailCodeKey {
        EmailCodeKey(self.member_id)
    }

    fn atomic_ordering(&self) -> EventAtomicOrdering {
        EventAtomicOrdering::Relaxed
    }
}
