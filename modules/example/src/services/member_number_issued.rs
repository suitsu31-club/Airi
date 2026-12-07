//! `example.member_number_issued`: a member was given its number.

use notification::services::channel::ChannelKey;
use notification::services::email::{EMAIL, EmailKind};
use notification::services::inbox::{INBOX, InboxKind};
use notification::services::kind::{Category, Identity, NotificationKind};
use uuid::Uuid;

/// Tells a member the number it was given when its account became active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberNumberIssued {
    pub member_id: Uuid,
    pub number: i64,
}

impl NotificationKind for MemberNumberIssued {
    const KEY: &'static str = "example.member_number_issued";
    const CATEGORY: Category = Category::Membership;
    const MANDATORY: bool = false;
    const DEFAULT_CHANNELS: &'static [ChannelKey] = &[EMAIL, INBOX];

    fn identity(&self, identity: &mut Identity) {
        // One notice per member: a number never changes.
        identity.push_uuid(self.member_id);
    }
}

notification::email_templates!(MemberNumberIssued {
    En => ("member_number_issued/en/email_subject.txt", "member_number_issued/en/email.html"),
    Ja => ("member_number_issued/ja/email_subject.txt", "member_number_issued/ja/email.html"),
});

impl EmailKind for MemberNumberIssued {}

notification::inbox_templates!(MemberNumberIssued {
    En => ("member_number_issued/en/inbox_title.txt", "member_number_issued/en/inbox_body.txt"),
    Ja => ("member_number_issued/ja/inbox_title.txt", "member_number_issued/ja/inbox_body.txt"),
});

impl InboxKind for MemberNumberIssued {}
