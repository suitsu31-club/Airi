//! Gives a member its number once its account is active, and tells them.

use crate::services::member_number::{IssueNumber, MemberNumberService};
use crate::services::member_number_issued::MemberNumberIssued;
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::events::member::{MemberActivated, MemberCreated};
use notification::services::channel::ChannelSet;
use notification::services::deliver::{Deliver, NotificationService};
use rebac::Subject;
use std::num::NonZeroUsize;
use uuid::Uuid;
use wakuwaku::iggy::EventHandler;
use wakuwaku::iggy::error::HandleError;

/// Consumer of `membership_member`'s [`MemberCreated`] (members created
/// active) and [`MemberActivated`]: gives the member its number and tells
/// them. Both steps are idempotent, so a redelivered event changes nothing.
pub struct IssueNumberWhenActive<S> {
    numbers: MemberNumberService,
    notifier: NotificationService<S>,
}

impl<S> IssueNumberWhenActive<S> {
    pub const fn new(numbers: MemberNumberService, notifier: NotificationService<S>) -> Self {
        Self { numbers, notifier }
    }
}

impl<S: ChannelSet<MemberNumberIssued>> IssueNumberWhenActive<S> {
    async fn issue(&self, member_id: Uuid) -> Result<(), HandleError> {
        let Some(issued) = self
            .numbers
            .process(IssueNumber {
                member: MemberId(member_id),
            })
            .await?
        else {
            return Ok(());
        };
        self.notifier
            .process(Deliver {
                kind: MemberNumberIssued {
                    member_id,
                    number: issued.number,
                },
                recipients: vec![Subject::Member(member_id)],
            })
            .await?;
        Ok(())
    }
}

impl<S: ChannelSet<MemberNumberIssued>> EventHandler<MemberActivated> for IssueNumberWhenActive<S> {
    const MAX_BATCH: NonZeroUsize = NonZeroUsize::MIN;

    #[tracing::instrument(skip_all, err)]
    async fn handle(&self, run: &[MemberActivated]) -> Result<(), HandleError> {
        for event in run {
            self.issue(event.member_id).await?;
        }
        Ok(())
    }
}

impl<S: ChannelSet<MemberNumberIssued>> EventHandler<MemberCreated> for IssueNumberWhenActive<S> {
    const MAX_BATCH: NonZeroUsize = NonZeroUsize::MIN;

    #[tracing::instrument(skip_all, err)]
    async fn handle(&self, run: &[MemberCreated]) -> Result<(), HandleError> {
        // An invited member gets its number when it is activated.
        for event in run.iter().filter(|event| !event.invited) {
            self.issue(event.member_id).await?;
        }
        Ok(())
    }
}
