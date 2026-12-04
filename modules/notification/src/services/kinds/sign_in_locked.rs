//! `auth.sign_in_locked`: sign-in attempts on a member's account failed so
//! often that new ones are refused for a while (`auth`'s
//! `IdentifierLocked`).

use crate::services::channel::ChannelKey;
use crate::services::email::{EMAIL, EmailKind};
use crate::services::inbox::{INBOX, InboxKind};
use crate::services::kind::{Category, Identity, NotificationKind};
use crate::utils::time::utc_minute;
use uuid::Uuid;

/// Tells a member that sign-in to their account is locked, until when, and
/// where the last attempt came from. Mandatory: a member can't turn off
/// hearing that someone is trying their account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInLocked {
    pub member_id: Uuid,
    pub locked_at_unix_ms: i64,
    /// When attempts are accepted again, as `YYYY-MM-DD HH:MM UTC`.
    pub locked_until: String,
    /// The client address of the attempt that locked it.
    pub ip: String,
}

impl SignInLocked {
    /// `None` when `locked_until_unix_ms` is outside the dates `time`
    /// represents.
    pub fn new(
        member_id: Uuid,
        locked_at_unix_ms: i64,
        locked_until_unix_ms: i64,
        ip: String,
    ) -> Option<Self> {
        Some(Self {
            member_id,
            locked_at_unix_ms,
            locked_until: utc_minute(locked_until_unix_ms)?,
            ip,
        })
    }
}

impl NotificationKind for SignInLocked {
    const KEY: &'static str = "auth.sign_in_locked";
    const CATEGORY: Category = Category::Security;
    const MANDATORY: bool = true;
    const DEFAULT_CHANNELS: &'static [ChannelKey] = &[EMAIL, INBOX];

    fn identity(&self, identity: &mut Identity) {
        // One notice per lockout: a later one is another occurrence.
        identity
            .push_uuid(self.member_id)
            .push_i64(self.locked_at_unix_ms);
    }
}

crate::email_templates!(SignInLocked {
    En => ("sign_in_locked/en/email_subject.txt", "sign_in_locked/en/email.html"),
    Ja => ("sign_in_locked/ja/email_subject.txt", "sign_in_locked/ja/email.html"),
});

impl EmailKind for SignInLocked {}

crate::inbox_templates!(SignInLocked {
    En => ("sign_in_locked/en/inbox_title.txt", "sign_in_locked/en/inbox_body.txt"),
    Ja => ("sign_in_locked/ja/inbox_title.txt", "sign_in_locked/ja/inbox_body.txt"),
});

impl InboxKind for SignInLocked {}
