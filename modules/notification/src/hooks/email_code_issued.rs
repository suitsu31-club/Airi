//! Mails a member the code (and link) `auth` issued: to sign in, or to the
//! address it verifies.
//!
//! The member is the recipient, so a member deleted meanwhile gets
//! nothing. A sign-in code goes to the member's notification addresses; a
//! verification code to the address in the event, unverified. A code that
//! ran out before it could be mailed is dropped: it would work for nobody.

use crate::services::channel::ChannelSet;
use crate::services::deliver::{Deliver, NotificationService};
use crate::services::kinds::email_code::EmailCode;
use anyhow::anyhow;
use auth::events::email_code::{EmailCodeIssued, EmailCodePurpose};
use base::Error;
use kanau::processor::Processor;
use rebac::Subject;
use std::num::NonZeroUsize;
use std::time::SystemTime;
use type_safe_data::mail::EmailAddress;
use wakuwaku::ServiceCreation;
use wakuwaku::iggy::EventHandler;
use wakuwaku::iggy::error::HandleError;

/// Consumer of `auth_email_code`'s [`EmailCodeIssued`].
pub struct NotifyEmailCodeIssued<S> {
    notifier: NotificationService<S>,
}

impl<S: Clone> ServiceCreation for NotifyEmailCodeIssued<S> {
    type Dep = NotificationService<S>;

    fn create_service(notifier: Self::Dep) -> Self {
        Self { notifier }
    }
}

impl<S: ChannelSet<EmailCode>> EventHandler<EmailCodeIssued> for NotifyEmailCodeIssued<S> {
    const MAX_BATCH: NonZeroUsize = NonZeroUsize::MIN;

    #[tracing::instrument(skip_all, err)]
    async fn handle(&self, run: &[EmailCodeIssued]) -> Result<(), HandleError> {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |since| {
                i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
            });
        for event in run.iter().filter(|event| event.expires_at_unix_ms > now) {
            let address = event
                .address
                .clone()
                .map(|address| {
                    EmailAddress::new(address).ok_or_else(|| {
                        Error::BusinessPanic(anyhow!("a code's address is not an email address"))
                    })
                })
                .transpose()?;
            let kind = EmailCode::new(
                event.issue_id,
                event.purpose == EmailCodePurpose::ContactVerification,
                event.code.clone(),
                event.link.clone(),
                event.expires_at_unix_ms,
                address,
            )
            .ok_or_else(|| Error::BusinessPanic(anyhow!("a code expires out of range")))?;
            self.notifier
                .process(Deliver {
                    kind,
                    recipients: vec![Subject::Member(event.member_id)],
                })
                .await?;
        }
        Ok(())
    }
}
