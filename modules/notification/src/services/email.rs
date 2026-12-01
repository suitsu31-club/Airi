//! The email channel, through `mailer`'s `SendEmail`, and email templates.
//!
//! An email kind renders a subject and an HTML body per locale from askama
//! templates (`templates/<kind>/<locale>/email_subject.txt` and
//! `email.html`, the body extending `templates/layout/email.html`), bound
//! to the kind with [`email_templates!`](crate::email_templates). The HTML
//! is escaped by default; the subject is plain text.
//!
//! The message goes to the kind's own address if it names one
//! ([`EmailKind::email_address`]), otherwise to the recipient's notification
//! addresses, read at delivery time. It is sent as the sender named in
//! [`EmailConfig`].

use crate::config::EmailConfig;
use crate::services::channel::{Channel, ChannelDelivery, ChannelKey, ChannelOutcome};
use crate::services::kind::{NotificationKind, Render, RenderContext};
use anyhow::anyhow;
use base::Error;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use mailer::services::mailer::{ActiveSender, EmailFormat, MailContent, MailerService, SendEmail};
use serde::{Deserialize, Serialize};
use std::fmt::{self, Debug, Formatter};
use type_safe_data::mail::EmailAddress;
use wakuwaku::proof::{CheckOrder, ValidateError, prove};

/// The key of [`EmailChannel`].
pub const EMAIL: ChannelKey = ChannelKey("email");

/// A kind's email, stored before it is sent.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailMessage {
    pub subject: String,
    pub html: String,
    /// The kind's own address ([`EmailKind::email_address`]); `None` sends to
    /// the recipient's notification addresses.
    pub to: Option<EmailAddress>,
    /// Display name in the To header, empty for none.
    pub to_name: String,
}

/// Shows only lengths: messages carry sign-in links and codes.
impl Debug for EmailMessage {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("EmailMessage")
            .field("subject_len", &self.subject.len())
            .field("html_len", &self.html.len())
            .finish()
    }
}

/// A subject and an HTML body in one locale.
pub struct RenderedEmail {
    pub subject: String,
    pub html: String,
}

/// A kind's email templates. Implement it with
/// [`email_templates!`](crate::email_templates).
pub trait EmailTemplates {
    /// The email in `cx.locale`.
    fn render_email(&self, cx: &RenderContext) -> askama::Result<RenderedEmail>;
}

/// A kind sent by email.
pub trait EmailKind: NotificationKind + EmailTemplates {
    /// Send here instead of the recipient's addresses, even if the address
    /// is unverified (an invitation, a contact-address verification).
    fn email_address(&self) -> Option<&EmailAddress> {
        None
    }
}

impl<K: EmailKind> Render<EmailChannel> for K {
    fn render(&self, cx: &RenderContext) -> Result<EmailMessage, Error> {
        let rendered = self.render_email(cx).map_err(|error| {
            Error::BusinessPanic(anyhow!("rendering {} for email: {error}", K::KEY))
        })?;
        Ok(EmailMessage {
            subject: rendered.subject.trim().to_owned(),
            html: rendered.html,
            to: self.email_address().cloned(),
            to_name: cx.recipient_name.clone().unwrap_or_default(),
        })
    }
}

/// Implements [`EmailTemplates`] for a kind from one subject template and
/// one HTML template per locale. Paths are relative to the crate's
/// `templates/` directory; templates see the kind as `kind` and the
/// [`RenderContext`] as `cx`.
///
/// ```ignore
/// notification::email_templates!(MyKind {
///     En => ("my_kind/en/email_subject.txt", "my_kind/en/email.html"),
///     Ja => ("my_kind/ja/email_subject.txt", "my_kind/ja/email.html"),
/// });
/// ```
///
/// Leaving out a locale fails to compile (the match on it is not
/// exhaustive), and so do a missing template file and a misspelled field.
/// A crate outside `notification` that uses it needs its own
/// `askama = { workspace = true }` dependency and its own `templates/`
/// directory.
#[macro_export]
macro_rules! email_templates {
    ($kind:ty { $( $locale:ident => ($subject:tt, $html:tt) ),+ $(,)? }) => {
        impl $crate::services::email::EmailTemplates for $kind {
            fn render_email(
                &self,
                cx: &$crate::services::kind::RenderContext,
            ) -> ::askama::Result<$crate::services::email::RenderedEmail> {
                match cx.locale {
                    $(
                        $crate::utils::locale::Locale::$locale => {
                            // A template may leave either field unused.
                            #[allow(dead_code)]
                            #[derive(::askama::Template)]
                            #[template(path = $subject)]
                            struct Subject<'a> {
                                kind: &'a $kind,
                                cx: &'a $crate::services::kind::RenderContext,
                            }

                            #[allow(dead_code)]
                            #[derive(::askama::Template)]
                            #[template(path = $html)]
                            struct Html<'a> {
                                kind: &'a $kind,
                                cx: &'a $crate::services::kind::RenderContext,
                            }

                            Ok($crate::services::email::RenderedEmail {
                                subject: ::askama::Template::render(&Subject { kind: self, cx })?,
                                html: ::askama::Template::render(&Html { kind: self, cx })?,
                            })
                        }
                    )+
                }
            }
        }
    };
}

/// Sends notices through `mailer`.
#[derive(Clone)]
pub struct EmailChannel {
    mailer: MailerService,
    config: ConfigLoader,
}

impl EmailChannel {
    pub const fn new(mailer: MailerService, config: ConfigLoader) -> Self {
        Self { mailer, config }
    }
}

impl Channel for EmailChannel {
    const KEY: ChannelKey = EMAIL;
    type Message = EmailMessage;
}

impl Processor<ChannelDelivery<EmailMessage>> for EmailChannel {
    type Output = ChannelOutcome;
    type Error = Error;

    /// One `SendEmail` per address, all requested at the delivery's
    /// `created_at`, so a retry stores nothing twice in `mailer`. No address:
    /// [`ChannelOutcome::Skipped`].
    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ChannelDelivery<EmailMessage>) -> Result<ChannelOutcome, Error> {
        let message = input.message;
        let addresses = match message.to {
            Some(address) => vec![address],
            None => input.recipient.addresses,
        };
        if addresses.is_empty() {
            return Ok(ChannelOutcome::Skipped);
        }

        let config = self
            .config
            .process(LoadConfig::<EmailConfig>::new())
            .await?;
        for address in addresses {
            let send_as = match &config.sender {
                None => None,
                Some(name) => {
                    match prove::<_, ActiveSender>(
                        name.clone(),
                        &self.mailer,
                        CheckOrder::Sequential,
                    )
                    .await
                    {
                        Ok(sender) => Some(sender),
                        // An operator can fix the config, so retry.
                        Err(ValidateError::Deny(reason)) => {
                            return Err(Error::Io(anyhow!(
                                "notification sender {name:?} cannot send: {}",
                                reason.0
                            )));
                        }
                        Err(ValidateError::IoError(error)) => return Err(error),
                    }
                }
            };
            self.mailer
                .process(SendEmail {
                    requested_at: input.requested_at,
                    send_as,
                    send_to_address: address,
                    send_to_name: message.to_name.clone(),
                    title: message.subject.clone(),
                    content: MailContent(message.html.clone()),
                    format: EmailFormat::Html,
                    send_before_or_cancel: None,
                })
                .await?;
        }
        Ok(ChannelOutcome::Delivered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::kind::{Category, Identity};
    use crate::utils::locale::Locale;

    struct TestNotice {
        name: String,
    }

    impl NotificationKind for TestNotice {
        const KEY: &'static str = "test.notice";
        const CATEGORY: Category = Category::Membership;
        const MANDATORY: bool = false;
        const DEFAULT_CHANNELS: &'static [ChannelKey] = &[EMAIL];

        fn identity(&self, identity: &mut Identity) {
            identity.push_str(&self.name);
        }
    }

    crate::email_templates!(TestNotice {
        En => ("test_notice/en/email_subject.txt", "test_notice/en/email.html"),
        Ja => ("test_notice/ja/email_subject.txt", "test_notice/ja/email.html"),
    });

    impl EmailKind for TestNotice {}

    fn render(locale: Locale) -> EmailMessage {
        let kind = TestNotice {
            name: "<b>Ann</b>".to_owned(),
        };
        let cx = RenderContext {
            locale,
            site_name: "Airi".to_owned(),
            recipient_name: Some("Ann".to_owned()),
        };
        <TestNotice as Render<EmailChannel>>::render(&kind, &cx).unwrap()
    }

    #[test]
    fn the_subject_is_plain_text_and_the_body_is_escaped_html() {
        let message = render(Locale::En);
        assert_eq!(message.subject, "Hello <b>Ann</b>");
        assert!(
            message.html.contains("&#60;b&#62;Ann&#60;/b&#62;"),
            "{}",
            message.html
        );
        assert!(!message.html.contains("<b>Ann"));
        assert!(message.html.contains(r#"lang="en""#));
        assert_eq!(message.to, None);
        assert_eq!(message.to_name, "Ann");
    }

    #[test]
    fn each_locale_has_its_own_templates() {
        let message = render(Locale::Ja);
        assert!(
            message.subject.starts_with("こんにちは"),
            "{}",
            message.subject
        );
        assert!(message.html.contains(r#"lang="ja""#));
    }
}
