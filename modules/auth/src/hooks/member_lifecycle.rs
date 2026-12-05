//! Ends a member's sessions when the member is suspended or deleted.
//!
//! The authentication path already rejects an inactive member's sessions;
//! this deletes them, so they don't come back with a reinstatement. A
//! redelivered event may end sessions created after a reinstatement; that
//! only costs a sign-in.

use crate::events::session::RevocationReason;
use crate::services::session::{EndMemberSessions, SessionService};
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::events::member::{MemberDeleted, MemberSuspended};
use std::num::NonZeroUsize;
use uuid::Uuid;
use wakuwaku::ServiceCreation;
use wakuwaku::iggy::EventHandler;
use wakuwaku::iggy::error::HandleError;

/// Consumer of `membership_member`'s [`MemberSuspended`] and
/// [`MemberDeleted`].
pub struct MemberLifecycleHook {
    sessions: SessionService,
}

impl ServiceCreation for MemberLifecycleHook {
    type Dep = SessionService;

    fn create_service(sessions: SessionService) -> Self {
        Self { sessions }
    }
}

impl MemberLifecycleHook {
    async fn end(&self, member: Uuid, reason: RevocationReason) -> Result<(), HandleError> {
        self.sessions
            .process(EndMemberSessions {
                member: MemberId(member),
                except: None,
                reason,
                actor: None,
            })
            .await?;
        Ok(())
    }
}

impl EventHandler<MemberSuspended> for MemberLifecycleHook {
    const MAX_BATCH: NonZeroUsize = NonZeroUsize::MIN;

    #[tracing::instrument(skip_all, err)]
    async fn handle(&self, run: &[MemberSuspended]) -> Result<(), HandleError> {
        for event in run {
            self.end(event.member_id, RevocationReason::MemberSuspended)
                .await?;
        }
        Ok(())
    }
}

impl EventHandler<MemberDeleted> for MemberLifecycleHook {
    const MAX_BATCH: NonZeroUsize = NonZeroUsize::MIN;

    #[tracing::instrument(skip_all, err)]
    async fn handle(&self, run: &[MemberDeleted]) -> Result<(), HandleError> {
        for event in run {
            self.end(event.member_id, RevocationReason::MemberDeleted)
                .await?;
        }
        Ok(())
    }
}
