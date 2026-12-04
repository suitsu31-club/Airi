//! `membership.join_request_decided`: a member's request to join a group was
//! approved, rejected, or expired (`membership`'s `JoinRequestDecided`).

use crate::services::channel::ChannelKey;
use crate::services::email::{EMAIL, EmailKind};
use crate::services::inbox::{INBOX, InboxKind};
use crate::services::kind::{Category, Identity, NotificationKind};
use membership::events::group::JoinRequestOutcome;
use uuid::Uuid;

/// Tells a member how their request to join a group closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinRequestDecided {
    pub request_id: Uuid,
    pub group_name: String,
    pub outcome: JoinRequestOutcome,
}

impl JoinRequestDecided {
    /// The member is a direct member of the group now.
    pub fn approved(&self) -> bool {
        self.outcome == JoinRequestOutcome::Approved
    }

    /// Nobody decided before it expired.
    pub fn expired(&self) -> bool {
        self.outcome == JoinRequestOutcome::Expired
    }
}

impl NotificationKind for JoinRequestDecided {
    const KEY: &'static str = "membership.join_request_decided";
    const CATEGORY: Category = Category::Membership;
    const MANDATORY: bool = false;
    const DEFAULT_CHANNELS: &'static [ChannelKey] = &[EMAIL, INBOX];

    fn identity(&self, identity: &mut Identity) {
        // A request closes once.
        identity.push_uuid(self.request_id);
    }
}

crate::email_templates!(JoinRequestDecided {
    En => ("join_request_decided/en/email_subject.txt", "join_request_decided/en/email.html"),
    Ja => ("join_request_decided/ja/email_subject.txt", "join_request_decided/ja/email.html"),
});

impl EmailKind for JoinRequestDecided {}

crate::inbox_templates!(JoinRequestDecided {
    En => ("join_request_decided/en/inbox_title.txt", "join_request_decided/en/inbox_body.txt"),
    Ja => ("join_request_decided/ja/inbox_title.txt", "join_request_decided/ja/inbox_body.txt"),
});

impl InboxKind for JoinRequestDecided {}
