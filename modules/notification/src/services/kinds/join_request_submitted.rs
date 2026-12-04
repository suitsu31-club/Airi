//! `membership.join_request_submitted`: a member asked to join a group, for
//! those who may approve it (`membership`'s `JoinRequestSubmitted`).

use crate::services::channel::ChannelKey;
use crate::services::email::{EMAIL, EmailKind};
use crate::services::inbox::{INBOX, InboxKind};
use crate::services::kind::{Category, Identity, NotificationKind};
use crate::utils::time::utc_minute_before;
use uuid::Uuid;

/// Tells an approver that a member asked to join a group, and until when it
/// can be decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinRequestSubmitted {
    pub request_id: Uuid,
    pub group_name: String,
    /// The display name of the member asking.
    pub member_name: Option<String>,
    /// The last minute it can be decided in, as `YYYY-MM-DD HH:MM UTC`.
    pub expires_at: String,
}

impl JoinRequestSubmitted {
    /// `None` when `expires_at_ms` is outside the dates `time` represents.
    pub fn new(
        request_id: Uuid,
        group_name: String,
        member_name: Option<String>,
        expires_at_ms: i64,
    ) -> Option<Self> {
        Some(Self {
            request_id,
            group_name,
            member_name,
            expires_at: utc_minute_before(expires_at_ms)?,
        })
    }
}

impl NotificationKind for JoinRequestSubmitted {
    const KEY: &'static str = "membership.join_request_submitted";
    const CATEGORY: Category = Category::Administration;
    const MANDATORY: bool = false;
    const DEFAULT_CHANNELS: &'static [ChannelKey] = &[EMAIL, INBOX];

    fn identity(&self, identity: &mut Identity) {
        identity.push_uuid(self.request_id);
    }
}

crate::email_templates!(JoinRequestSubmitted {
    En => ("join_request_submitted/en/email_subject.txt", "join_request_submitted/en/email.html"),
    Ja => ("join_request_submitted/ja/email_subject.txt", "join_request_submitted/ja/email.html"),
});

impl EmailKind for JoinRequestSubmitted {}

crate::inbox_templates!(JoinRequestSubmitted {
    En => ("join_request_submitted/en/inbox_title.txt", "join_request_submitted/en/inbox_body.txt"),
    Ja => ("join_request_submitted/ja/inbox_title.txt", "join_request_submitted/ja/inbox_body.txt"),
});

impl InboxKind for JoinRequestSubmitted {}
