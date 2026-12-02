//! Tells a member that sign-in to their account was locked after repeated
//! failed attempts.
//!
//! `auth` decides whether the member is told (`@auth/fail_to_ban`:
//! `notify_member`, at most once per `notify_interval_secs`) and says so in
//! the event; this hook delivers the notice when it does.

use crate::services::channel::ChannelSet;
use crate::services::deliver::{Deliver, NotificationService};
use crate::services::kinds::sign_in_locked::SignInLocked;
use anyhow::anyhow;
use auth::events::sign_in::IdentifierLocked;
use base::Error;
use kanau::processor::Processor;
use rebac::Subject;
use std::num::NonZeroUsize;
use wakuwaku::ServiceCreation;
use wakuwaku::iggy::EventHandler;
use wakuwaku::iggy::error::HandleError;

/// Consumer of `auth_sign_in`'s [`IdentifierLocked`].
pub struct NotifySignInLocked<S> {
    notifier: NotificationService<S>,
}

impl<S: Clone> ServiceCreation for NotifySignInLocked<S> {
    type Dep = NotificationService<S>;

    fn create_service(notifier: Self::Dep) -> Self {
        Self { notifier }
    }
}

impl<S: ChannelSet<SignInLocked>> EventHandler<IdentifierLocked> for NotifySignInLocked<S> {
    const MAX_BATCH: NonZeroUsize = NonZeroUsize::MIN;

    #[tracing::instrument(skip_all, err)]
    async fn handle(&self, run: &[IdentifierLocked]) -> Result<(), HandleError> {
        for event in run.iter().filter(|event| event.notify_member) {
            let kind = SignInLocked::new(
                event.member_id,
                event.locked_at_unix_ms,
                event.locked_until_unix_ms,
                event.ip.clone(),
            )
            .ok_or_else(|| Error::BusinessPanic(anyhow!("a lockout ends out of range")))?;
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
