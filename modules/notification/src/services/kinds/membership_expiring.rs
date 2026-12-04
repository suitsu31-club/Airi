//! `membership.membership_expiring`: a member's direct membership of a group
//! ends soon (`membership`'s `MembershipExpiring`).

use crate::services::channel::ChannelKey;
use crate::services::email::{EMAIL, EmailKind};
use crate::services::inbox::{INBOX, InboxKind};
use crate::services::kind::{Category, Identity, NotificationKind};
use crate::utils::time::utc_minute_before;
use uuid::Uuid;

/// Tells a member that their membership of a group ends, and when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MembershipExpiring {
    pub group_id: Uuid,
    pub subject_id: Uuid,
    pub valid_until_ms: i64,
    pub group_name: String,
    /// When the membership ends, as `YYYY-MM-DD HH:MM UTC`.
    pub ends_at: String,
}

impl MembershipExpiring {
    /// `None` when `valid_until_ms` is outside the dates `time` represents.
    pub fn new(
        group_id: Uuid,
        subject_id: Uuid,
        valid_until_ms: i64,
        group_name: String,
    ) -> Option<Self> {
        Some(Self {
            group_id,
            subject_id,
            valid_until_ms,
            group_name,
            ends_at: utc_minute_before(valid_until_ms)?,
        })
    }
}

impl NotificationKind for MembershipExpiring {
    const KEY: &'static str = "membership.membership_expiring";
    const CATEGORY: Category = Category::Membership;
    const MANDATORY: bool = false;
    const DEFAULT_CHANNELS: &'static [ChannelKey] = &[EMAIL, INBOX];

    fn identity(&self, identity: &mut Identity) {
        // An extended window ends at another time: a new notice.
        identity
            .push_uuid(self.group_id)
            .push_uuid(self.subject_id)
            .push_i64(self.valid_until_ms);
    }
}

crate::email_templates!(MembershipExpiring {
    En => ("membership_expiring/en/email_subject.txt", "membership_expiring/en/email.html"),
    Ja => ("membership_expiring/ja/email_subject.txt", "membership_expiring/ja/email.html"),
});

impl EmailKind for MembershipExpiring {}

crate::inbox_templates!(MembershipExpiring {
    En => ("membership_expiring/en/inbox_title.txt", "membership_expiring/en/inbox_body.txt"),
    Ja => ("membership_expiring/ja/inbox_title.txt", "membership_expiring/ja/inbox_body.txt"),
});

impl InboxKind for MembershipExpiring {}
