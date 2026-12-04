//! Tells those who may approve a join request that a member asked to join a
//! group.
//!
//! The approvers are looked up when the event is handled
//! (`FindJoinRequestApprovers`): the active members who hold root,
//! `membership.groups.write`, or `membership.group.members.write` on the
//! group or a group above it. The member who asked is left out, even when
//! it is one of them.

use crate::services::channel::ChannelSet;
use crate::services::deliver::{Deliver, NotificationService};
use crate::services::kinds::join_request_submitted::JoinRequestSubmitted;
use anyhow::anyhow;
use base::Error;
use kanau::processor::Processor;
use membership::entities::db::group::GroupId;
use membership::events::group::JoinRequestSubmitted as JoinRequestSubmittedEvent;
use membership::services::query::{FindJoinRequestApprovers, MembershipQueryService};
use rebac::Subject;
use std::num::NonZeroUsize;
use std::time::SystemTime;
use wakuwaku::iggy::EventHandler;
use wakuwaku::iggy::error::HandleError;

/// Consumer of `membership_group`'s [`JoinRequestSubmittedEvent`].
pub struct NotifyJoinRequestSubmitted<S> {
    notifier: NotificationService<S>,
    membership: MembershipQueryService,
}

impl<S> NotifyJoinRequestSubmitted<S> {
    pub const fn new(notifier: NotificationService<S>, membership: MembershipQueryService) -> Self {
        Self {
            notifier,
            membership,
        }
    }
}

impl<S: ChannelSet<JoinRequestSubmitted>> EventHandler<JoinRequestSubmittedEvent>
    for NotifyJoinRequestSubmitted<S>
{
    const MAX_BATCH: NonZeroUsize = NonZeroUsize::MIN;

    #[tracing::instrument(skip_all, err)]
    async fn handle(&self, run: &[JoinRequestSubmittedEvent]) -> Result<(), HandleError> {
        for event in run {
            let recipients: Vec<Subject> = self
                .membership
                .process(FindJoinRequestApprovers {
                    group: GroupId(event.group_id),
                    now: SystemTime::now(),
                })
                .await?
                .into_iter()
                .filter(|approver| approver.0 != event.member_id)
                .map(|approver| Subject::Member(approver.0))
                .collect();
            if recipients.is_empty() {
                tracing::info!(
                    group = %event.group_id,
                    "no approver to tell about a join request"
                );
                continue;
            }
            let kind = JoinRequestSubmitted::new(
                event.request_id,
                event.group_name.clone(),
                event.member_name.clone(),
                event.expires_at_ms,
            )
            .ok_or_else(|| Error::BusinessPanic(anyhow!("a join request expires out of range")))?;
            self.notifier.process(Deliver { kind, recipients }).await?;
        }
        Ok(())
    }
}
