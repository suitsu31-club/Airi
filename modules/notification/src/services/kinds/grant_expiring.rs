//! `membership.grant_expiring`: a role granted to a member ends soon
//! (`membership`'s `GrantExpiring`).

use crate::services::channel::ChannelKey;
use crate::services::email::{EMAIL, EmailKind};
use crate::services::inbox::{INBOX, InboxKind};
use crate::services::kind::{Category, Identity, NotificationKind};
use crate::utils::time::utc_minute_before;
use uuid::Uuid;

/// Tells a member that a role they hold ends, and when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantExpiring {
    pub grant_id: Uuid,
    pub valid_until_ms: i64,
    pub role_name: String,
    /// The group a group role covers; `None` for an organization role.
    pub group_name: Option<String>,
    /// When the grant ends, as `YYYY-MM-DD HH:MM UTC`.
    pub ends_at: String,
}

impl GrantExpiring {
    /// `None` when `valid_until_ms` is outside the dates `time` represents.
    pub fn new(
        grant_id: Uuid,
        valid_until_ms: i64,
        role_name: String,
        group_name: Option<String>,
    ) -> Option<Self> {
        Some(Self {
            grant_id,
            valid_until_ms,
            role_name,
            group_name,
            ends_at: utc_minute_before(valid_until_ms)?,
        })
    }
}

impl NotificationKind for GrantExpiring {
    const KEY: &'static str = "membership.grant_expiring";
    const CATEGORY: Category = Category::Membership;
    const MANDATORY: bool = false;
    const DEFAULT_CHANNELS: &'static [ChannelKey] = &[EMAIL, INBOX];

    fn identity(&self, identity: &mut Identity) {
        // An extended window ends at another time: a new notice.
        identity
            .push_uuid(self.grant_id)
            .push_i64(self.valid_until_ms);
    }
}

crate::email_templates!(GrantExpiring {
    En => ("grant_expiring/en/email_subject.txt", "grant_expiring/en/email.html"),
    Ja => ("grant_expiring/ja/email_subject.txt", "grant_expiring/ja/email.html"),
});

impl EmailKind for GrantExpiring {}

crate::inbox_templates!(GrantExpiring {
    En => ("grant_expiring/en/inbox_title.txt", "grant_expiring/en/inbox_body.txt"),
    Ja => ("grant_expiring/ja/inbox_title.txt", "grant_expiring/ja/inbox_body.txt"),
});

impl InboxKind for GrantExpiring {}
