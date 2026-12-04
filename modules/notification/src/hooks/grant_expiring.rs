//! Tells a member that a role granted to them ends soon.
//!
//! `membership` decides when (`@membership/lifecycle`
//! `expiry_notice_days`) and announces each end of a window once; this
//! hook delivers the notice to the member holding the grant. A grant held
//! by a group, or by a service account, tells no one: a group has no
//! single recipient, and a service account no address.

use crate::services::channel::ChannelSet;
use crate::services::deliver::{Deliver, NotificationService};
use crate::services::kinds::grant_expiring::GrantExpiring;
use anyhow::anyhow;
use base::Error;
use kanau::processor::Processor;
use membership::events::EventSubject;
use membership::events::grant::{GrantExpiring as GrantExpiringEvent, GrantHolder};
use rebac::Subject;
use std::num::NonZeroUsize;
use wakuwaku::ServiceCreation;
use wakuwaku::iggy::EventHandler;
use wakuwaku::iggy::error::HandleError;

/// Consumer of `membership_grant`'s [`GrantExpiringEvent`].
pub struct NotifyGrantExpiring<S> {
    notifier: NotificationService<S>,
}

impl<S: Clone> ServiceCreation for NotifyGrantExpiring<S> {
    type Dep = NotificationService<S>;

    fn create_service(notifier: Self::Dep) -> Self {
        Self { notifier }
    }
}

impl<S: ChannelSet<GrantExpiring>> EventHandler<GrantExpiringEvent> for NotifyGrantExpiring<S> {
    const MAX_BATCH: NonZeroUsize = NonZeroUsize::MIN;

    #[tracing::instrument(skip_all, err)]
    async fn handle(&self, run: &[GrantExpiringEvent]) -> Result<(), HandleError> {
        for event in run {
            let (GrantHolder::Subject(EventSubject::Member(member_id))
            | GrantHolder::GroupSubject {
                subject: EventSubject::Member(member_id),
                ..
            }) = event.holder
            else {
                continue;
            };
            let kind = GrantExpiring::new(
                event.grant_id,
                event.valid_until_ms,
                event.role_name.clone(),
                event.group_name.clone(),
            )
            .ok_or_else(|| Error::BusinessPanic(anyhow!("a grant ends out of range")))?;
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
