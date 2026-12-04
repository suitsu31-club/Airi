//! Topic `membership_invitation`: invitations.
//!
//! Published by `membership` (`InvitationService`); `notification` consumes
//! the topic.

use super::event;
use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::fmt::{self, Debug, Formatter};
use std::hash::DefaultHasher;
use uuid::Uuid;
use wakuwaku::iggy::{IggySuperPartitionName, PartitionKey};

/// Routes events of one invitation (by its ID) to `membership_invitation`.
/// `DefaultHasher` is stable while every publisher uses the pinned toolchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct InvitationKey(pub Uuid);

impl PartitionKey for InvitationKey {
    type PartitionMerge = DefaultHasher;
    const SUPER_PARTITION_NAME: IggySuperPartitionName =
        IggySuperPartitionName("membership_invitation");
}

/// **Public event**: an individual invitation was created with an address
/// to send it to. Its link holds the token, a bearer secret: a consumer
/// sends it to `address` and keeps it nowhere else.
///
/// Published by: `membership` (`CreateIndividualInvitation`)
/// Consumed by: `notification` (`NotifyInvitationIssued`)
/// Route: topic `membership_invitation`, type tag `1`, keyed by
/// [`InvitationKey`]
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
pub struct InvitationIssued {
    pub invitation_id: Uuid,
    /// The invited member: the notice's recipient.
    pub member_id: Uuid,
    /// Where to send it; unverified.
    pub address: String,
    /// The page of the web frontend that accepts it.
    pub link: String,
    /// The display name of whoever created it.
    pub inviter_name: Option<String>,
    /// Unix milliseconds from which it can't be redeemed.
    pub expires_at_ms: i64,
}

/// Leaves out the address and the link: the link holds a bearer secret.
impl Debug for InvitationIssued {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("InvitationIssued")
            .field("invitation_id", &self.invitation_id)
            .field("member_id", &self.member_id)
            .field("expires_at_ms", &self.expires_at_ms)
            .finish_non_exhaustive()
    }
}

event!(InvitationIssued, 1, InvitationKey, invitation_id);
