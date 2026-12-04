//! Sends an individual invitation to the address its creator gave.
//!
//! The invited member is the recipient, so a revoked invitation (its member
//! deleted) is skipped; the address comes from the event, not from the
//! member's verified addresses.

use crate::services::channel::ChannelSet;
use crate::services::deliver::{Deliver, NotificationService};
use crate::services::kinds::invitation::Invitation;
use anyhow::anyhow;
use base::Error;
use kanau::processor::Processor;
use membership::events::invitation::InvitationIssued;
use rebac::Subject;
use std::num::NonZeroUsize;
use type_safe_data::mail::EmailAddress;
use wakuwaku::ServiceCreation;
use wakuwaku::iggy::EventHandler;
use wakuwaku::iggy::error::HandleError;

/// Consumer of `membership_invitation`'s [`InvitationIssued`].
pub struct NotifyInvitationIssued<S> {
    notifier: NotificationService<S>,
}

impl<S: Clone> ServiceCreation for NotifyInvitationIssued<S> {
    type Dep = NotificationService<S>;

    fn create_service(notifier: Self::Dep) -> Self {
        Self { notifier }
    }
}

impl<S: ChannelSet<Invitation>> EventHandler<InvitationIssued> for NotifyInvitationIssued<S> {
    const MAX_BATCH: NonZeroUsize = NonZeroUsize::MIN;

    #[tracing::instrument(skip_all, err)]
    async fn handle(&self, run: &[InvitationIssued]) -> Result<(), HandleError> {
        for event in run {
            let address = EmailAddress::new(event.address.clone()).ok_or_else(|| {
                Error::BusinessPanic(anyhow!("an invitation's address is not an email address"))
            })?;
            let kind = Invitation::new(
                event.invitation_id,
                event.inviter_name.clone(),
                event.link.clone(),
                event.expires_at_ms,
                address,
            )
            .ok_or_else(|| Error::BusinessPanic(anyhow!("an invitation expires out of range")))?;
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
