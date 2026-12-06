//! Sends back-channel logout tokens when an `auth` session ends.
//!
//! Idempotent: an application's row is deleted once its token was
//! delivered or refused, so a redelivered event finds nothing left to send.
//! A failed delivery fails the event with a retryable error; the retry
//! sends only what is left.

use crate::services::backchannel::{BackChannelLogoutService, SendBackChannelLogout};
use auth::events::session::SessionRevoked;
use kanau::processor::Processor;
use std::num::NonZeroUsize;
use wakuwaku::ServiceCreation;
use wakuwaku::iggy::EventHandler;
use wakuwaku::iggy::error::HandleError;

/// Consumer of `auth_session`'s [`SessionRevoked`].
pub struct BackChannelLogoutHook {
    logout: BackChannelLogoutService,
}

impl ServiceCreation for BackChannelLogoutHook {
    type Dep = BackChannelLogoutService;

    fn create_service(logout: BackChannelLogoutService) -> Self {
        Self { logout }
    }
}

impl EventHandler<SessionRevoked> for BackChannelLogoutHook {
    const MAX_BATCH: NonZeroUsize = NonZeroUsize::MIN;

    #[tracing::instrument(skip_all, err)]
    async fn handle(&self, run: &[SessionRevoked]) -> Result<(), HandleError> {
        for event in run {
            self.logout
                .process(SendBackChannelLogout {
                    session_id: event.session_id,
                    member_id: event.member_id,
                })
                .await?;
        }
        Ok(())
    }
}
