//! Tells a member that a password was set on their account.
//!
//! Every change is told: a member who set it learns nothing new, and one
//! who didn't learns it in time to reset it.

use crate::services::channel::ChannelSet;
use crate::services::deliver::{Deliver, NotificationService};
use crate::services::kinds::password_changed::PasswordChanged;
use anyhow::anyhow;
use auth::events::credential::PasswordChanged as PasswordChangedEvent;
use base::Error;
use kanau::processor::Processor;
use rebac::Subject;
use std::num::NonZeroUsize;
use wakuwaku::ServiceCreation;
use wakuwaku::iggy::EventHandler;
use wakuwaku::iggy::error::HandleError;

/// Consumer of `auth_credential`'s [`PasswordChangedEvent`].
pub struct NotifyPasswordChanged<S> {
    notifier: NotificationService<S>,
}

impl<S: Clone> ServiceCreation for NotifyPasswordChanged<S> {
    type Dep = NotificationService<S>;

    fn create_service(notifier: Self::Dep) -> Self {
        Self { notifier }
    }
}

impl<S: ChannelSet<PasswordChanged>> EventHandler<PasswordChangedEvent>
    for NotifyPasswordChanged<S>
{
    const MAX_BATCH: NonZeroUsize = NonZeroUsize::MIN;

    #[tracing::instrument(skip_all, err)]
    async fn handle(&self, run: &[PasswordChangedEvent]) -> Result<(), HandleError> {
        for event in run {
            let kind = PasswordChanged::new(
                event.member_id,
                event.changed_at_unix_ms,
                event.sessions_ended,
            )
            .ok_or_else(|| Error::BusinessPanic(anyhow!("a password change out of range")))?;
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
