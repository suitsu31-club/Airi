//! `membership.invitation`: an individual invitation, mailed to the address
//! its creator gave (`membership`'s `InvitationIssued`).

use crate::services::channel::ChannelKey;
use crate::services::email::{EMAIL, EmailKind};
use crate::services::inbox::InboxKind;
use crate::services::kind::{Category, Identity, NotificationKind};
use crate::utils::time::utc_minute_before;
use std::fmt::{self, Debug, Formatter};
use type_safe_data::mail::EmailAddress;
use uuid::Uuid;

/// Invites someone to create their account, by the link that accepts the
/// invitation. Mandatory: an invitee has no preferences yet, and the
/// invitation is the whole message. Email only: the invitee can't read an
/// inbox before accepting, and the link must not sit in one.
#[derive(Clone, PartialEq, Eq)]
pub struct Invitation {
    pub invitation_id: Uuid,
    /// The display name of whoever created it.
    pub inviter_name: Option<String>,
    /// The page of the web frontend that accepts it; it holds the token.
    pub link: String,
    /// The last minute it can be accepted in, as `YYYY-MM-DD HH:MM UTC`.
    pub expires_at: String,
    /// Where it goes, unverified.
    pub address: EmailAddress,
}

impl Invitation {
    /// `None` when `expires_at_ms` is outside the dates `time` represents.
    pub fn new(
        invitation_id: Uuid,
        inviter_name: Option<String>,
        link: String,
        expires_at_ms: i64,
        address: EmailAddress,
    ) -> Option<Self> {
        Some(Self {
            invitation_id,
            inviter_name,
            link,
            expires_at: utc_minute_before(expires_at_ms)?,
            address,
        })
    }
}

/// Leaves out the link, which holds a bearer secret, and the address.
impl Debug for Invitation {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("Invitation")
            .field("invitation_id", &self.invitation_id)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

impl NotificationKind for Invitation {
    const KEY: &'static str = "membership.invitation";
    const CATEGORY: Category = Category::Membership;
    const MANDATORY: bool = true;
    const DEFAULT_CHANNELS: &'static [ChannelKey] = &[EMAIL];

    fn identity(&self, identity: &mut Identity) {
        identity.push_uuid(self.invitation_id);
    }
}

crate::email_templates!(Invitation {
    En => ("invitation/en/email_subject.txt", "invitation/en/email.html"),
    Ja => ("invitation/ja/email_subject.txt", "invitation/ja/email.html"),
});

impl EmailKind for Invitation {
    fn email_address(&self) -> Option<&EmailAddress> {
        Some(&self.address)
    }
}

// Never selected (mandatory, email only); the channel set needs it. Leaves
// out the link.
crate::inbox_templates!(Invitation {
    En => ("invitation/en/inbox_title.txt", "invitation/en/inbox_body.txt"),
    Ja => ("invitation/ja/inbox_title.txt", "invitation/ja/inbox_body.txt"),
});

impl InboxKind for Invitation {}
