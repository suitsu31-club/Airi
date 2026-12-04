//! Tells a member how their request to join a group closed: approved,
//! rejected, or expired.

use crate::services::channel::ChannelSet;
use crate::services::deliver::{Deliver, NotificationService};
use crate::services::kinds::join_request_decided::JoinRequestDecided;
use kanau::processor::Processor;
use membership::events::group::JoinRequestDecided as JoinRequestDecidedEvent;
use rebac::Subject;
use std::num::NonZeroUsize;
use wakuwaku::ServiceCreation;
use wakuwaku::iggy::EventHandler;
use wakuwaku::iggy::error::HandleError;

/// Consumer of `membership_group`'s [`JoinRequestDecidedEvent`].
pub struct NotifyJoinRequestDecided<S> {
    notifier: NotificationService<S>,
}

impl<S: Clone> ServiceCreation for NotifyJoinRequestDecided<S> {
    type Dep = NotificationService<S>;

    fn create_service(notifier: Self::Dep) -> Self {
        Self { notifier }
    }
}

impl<S: ChannelSet<JoinRequestDecided>> EventHandler<JoinRequestDecidedEvent>
    for NotifyJoinRequestDecided<S>
{
    const MAX_BATCH: NonZeroUsize = NonZeroUsize::MIN;

    #[tracing::instrument(skip_all, err)]
    async fn handle(&self, run: &[JoinRequestDecidedEvent]) -> Result<(), HandleError> {
        for event in run {
            let kind = JoinRequestDecided {
                request_id: event.request_id,
                group_name: event.group_name.clone(),
                outcome: event.outcome,
            };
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
