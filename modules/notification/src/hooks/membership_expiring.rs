//! Tells a member that their membership of a group ends soon.
//!
//! `membership` decides when (`@membership/lifecycle`
//! `expiry_notice_days`) and announces each end of a window once; this
//! hook delivers the notice to the member. A service account gets nothing:
//! it has no address.

use crate::services::channel::ChannelSet;
use crate::services::deliver::{Deliver, NotificationService};
use crate::services::kinds::membership_expiring::MembershipExpiring;
use anyhow::anyhow;
use base::Error;
use kanau::processor::Processor;
use membership::events::EventSubject;
use membership::events::group::MembershipExpiring as MembershipExpiringEvent;
use rebac::Subject;
use std::num::NonZeroUsize;
use wakuwaku::ServiceCreation;
use wakuwaku::iggy::EventHandler;
use wakuwaku::iggy::error::HandleError;

/// Consumer of `membership_group`'s [`MembershipExpiringEvent`].
pub struct NotifyMembershipExpiring<S> {
    notifier: NotificationService<S>,
}

impl<S: Clone> ServiceCreation for NotifyMembershipExpiring<S> {
    type Dep = NotificationService<S>;

    fn create_service(notifier: Self::Dep) -> Self {
        Self { notifier }
    }
}

impl<S: ChannelSet<MembershipExpiring>> EventHandler<MembershipExpiringEvent>
    for NotifyMembershipExpiring<S>
{
    const MAX_BATCH: NonZeroUsize = NonZeroUsize::MIN;

    #[tracing::instrument(skip_all, err)]
    async fn handle(&self, run: &[MembershipExpiringEvent]) -> Result<(), HandleError> {
        for event in run {
            let EventSubject::Member(member_id) = event.subject else {
                continue;
            };
            let kind = MembershipExpiring::new(
                event.group_id,
                member_id,
                event.valid_until_ms,
                event.group_name.clone(),
            )
            .ok_or_else(|| Error::BusinessPanic(anyhow!("a membership ends out of range")))?;
            self.notifier
                .process(Deliver {
                    kind,
                    recipients: vec![Subject::Member(member_id)],
                })
                .await?;
        }
        Ok(())
    }
}
