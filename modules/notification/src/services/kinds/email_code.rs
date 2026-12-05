//! `auth.email_code`: a code and a link that sign a member in or verify a
//! contact address (`auth`'s `EmailCodeIssued`).

use crate::services::channel::ChannelKey;
use crate::services::email::{EMAIL, EmailKind};
use crate::services::inbox::InboxKind;
use crate::services::kind::{Category, Identity, NotificationKind};
use crate::utils::time::utc_minute_before;
use std::fmt::{self, Debug, Formatter};
use type_safe_data::mail::EmailAddress;
use uuid::Uuid;

/// Mails a member a code to type, and a link that does the same.
/// Mandatory: the member asked for it, and can't sign in without it. Email
/// only: the code and the link are bearer secrets that must not sit in an
/// inbox, and a member signing in can't read one.
#[derive(Clone, PartialEq, Eq)]
pub struct EmailCode {
    pub issue_id: Uuid,
    /// `true`: it verifies the address it is sent to; otherwise it signs in
    /// (or steps up).
    pub verifies_address: bool,
    /// The code to type, if the sign-in offers it.
    pub code: Option<String>,
    /// The page of the web frontend that holds the link's token, if the
    /// sign-in offers it.
    pub link: Option<String>,
    /// The last minute they work in, as `YYYY-MM-DD HH:MM UTC`.
    pub expires_at: String,
    /// Where it goes when it verifies an address, unverified; `None` sends
    /// to the member's notification addresses.
    pub address: Option<EmailAddress>,
}

impl EmailCode {
    /// `None` when `expires_at_ms` is outside the dates `time` represents.
    pub fn new(
        issue_id: Uuid,
        verifies_address: bool,
        code: Option<String>,
        link: Option<String>,
        expires_at_ms: i64,
        address: Option<EmailAddress>,
    ) -> Option<Self> {
        Some(Self {
            issue_id,
            verifies_address,
            code,
            link,
            expires_at: utc_minute_before(expires_at_ms)?,
            address,
        })
    }
}

/// Leaves out the code, the link and the address.
impl Debug for EmailCode {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("EmailCode")
            .field("issue_id", &self.issue_id)
            .field("verifies_address", &self.verifies_address)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

impl NotificationKind for EmailCode {
    const KEY: &'static str = "auth.email_code";
    const CATEGORY: Category = Category::Security;
    const MANDATORY: bool = true;
    const DEFAULT_CHANNELS: &'static [ChannelKey] = &[EMAIL];

    fn identity(&self, identity: &mut Identity) {
        // One message per code: asking again issues another.
        identity.push_uuid(self.issue_id);
    }
}

crate::email_templates!(EmailCode {
    En => ("email_code/en/email_subject.txt", "email_code/en/email.html"),
    Ja => ("email_code/ja/email_subject.txt", "email_code/ja/email.html"),
});

impl EmailKind for EmailCode {
    fn email_address(&self) -> Option<&EmailAddress> {
        self.address.as_ref()
    }
}

// Never selected (mandatory, email only); the channel set needs it. Leaves
// out the code and the link.
crate::inbox_templates!(EmailCode {
    En => ("email_code/en/inbox_title.txt", "email_code/en/inbox_body.txt"),
    Ja => ("email_code/ja/inbox_title.txt", "email_code/ja/inbox_body.txt"),
});

impl InboxKind for EmailCode {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::email::EmailChannel;
    use crate::services::kind::{Render, RenderContext};
    use crate::utils::locale::Locale;

    fn render(kind: &EmailCode, locale: Locale) -> String {
        let cx = RenderContext {
            locale,
            site_name: "Airi".to_owned(),
            recipient_name: Some("Ann".to_owned()),
        };
        <EmailCode as Render<EmailChannel>>::render(kind, &cx)
            .unwrap()
            .html
    }

    #[test]
    fn a_sign_in_mail_holds_what_the_flow_offers() {
        // 2026-12-03 10:15:00 UTC.
        let expires = 1_796_292_900_000;
        let both = EmailCode::new(
            Uuid::nil(),
            false,
            Some("012345".to_owned()),
            Some("https://id.example.com/sign-in/link/mln_abc".to_owned()),
            expires,
            None,
        )
        .unwrap();
        for locale in [Locale::En, Locale::Ja] {
            let html = render(&both, locale);
            assert!(html.contains("012345"), "{html}");
            assert!(html.contains("/sign-in/link/mln_abc"), "{html}");
            assert!(html.contains("2026-12-03 10:15 UTC"), "{html}");
        }

        let code_only = EmailCode {
            link: None,
            ..both.clone()
        };
        let html = render(&code_only, Locale::En);
        assert!(html.contains("012345") && !html.contains("<a "), "{html}");
        let link_only = EmailCode { code: None, ..both };
        let html = render(&link_only, Locale::En);
        assert!(
            !html.contains("012345") && html.contains("mln_abc"),
            "{html}"
        );
    }
}
