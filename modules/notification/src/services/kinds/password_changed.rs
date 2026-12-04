//! `auth.password_changed`: a member set a password (`auth`'s
//! `PasswordChanged`).

use crate::services::channel::ChannelKey;
use crate::services::email::{EMAIL, EmailKind};
use crate::services::inbox::{INBOX, InboxKind};
use crate::services::kind::{Category, Identity, NotificationKind};
use crate::utils::time::utc_minute_before;
use uuid::Uuid;

/// Tells a member that a password was set on their account, when, and how
/// many other sessions it signed out. Mandatory: a member can't turn off
/// hearing that someone else may have taken over their account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswordChanged {
    pub member_id: Uuid,
    pub changed_at_unix_ms: i64,
    /// When it was set, as `YYYY-MM-DD HH:MM UTC`.
    pub changed_at: String,
    /// How many other sessions it ended.
    pub sessions_ended: u64,
}

impl PasswordChanged {
    /// `None` when `changed_at_unix_ms` is outside the dates `time`
    /// represents.
    pub fn new(member_id: Uuid, changed_at_unix_ms: i64, sessions_ended: u64) -> Option<Self> {
        Some(Self {
            member_id,
            changed_at_unix_ms,
            changed_at: utc_minute_before(changed_at_unix_ms)?,
            sessions_ended,
        })
    }
}

impl NotificationKind for PasswordChanged {
    const KEY: &'static str = "auth.password_changed";
    const CATEGORY: Category = Category::Security;
    const MANDATORY: bool = true;
    const DEFAULT_CHANNELS: &'static [ChannelKey] = &[EMAIL, INBOX];

    fn identity(&self, identity: &mut Identity) {
        // One notice per change.
        identity
            .push_uuid(self.member_id)
            .push_i64(self.changed_at_unix_ms);
    }
}

crate::email_templates!(PasswordChanged {
    En => ("password_changed/en/email_subject.txt", "password_changed/en/email.html"),
    Ja => ("password_changed/ja/email_subject.txt", "password_changed/ja/email.html"),
});

impl EmailKind for PasswordChanged {}

crate::inbox_templates!(PasswordChanged {
    En => ("password_changed/en/inbox_title.txt", "password_changed/en/inbox_body.txt"),
    Ja => ("password_changed/ja/inbox_title.txt", "password_changed/ja/inbox_body.txt"),
});

impl InboxKind for PasswordChanged {}
