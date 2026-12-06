//! The end-session endpoint's state in Redis: the logout requests waiting
//! for the member to confirm signing out ([`LOGOUT_REQUESTS`]).

use crate::utils::token::TokenHash;
use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::time::Duration;
use uuid::Uuid;
use wakuwaku::entity::redis::collection::cache::Cache;

/// A logout request, between `/end_session` and the member's answer.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    RkyvMessageSer,
    RkyvMessageDe,
)]
pub struct LogoutRequestState {
    /// The browser's session when the request came in: the one confirming
    /// ends.
    pub session_id: Uuid,
    /// The client that asked, if the request named one.
    pub application_id: Option<Uuid>,
    /// Where the browser goes once answered: the client's post-logout
    /// redirect URI or a page of the web frontend.
    pub location: String,
}

/// Each request by the hash of its ID (`lgr_…`); it lives 10 minutes.
/// Answering removes it.
pub const LOGOUT_REQUESTS: Cache<TokenHash, LogoutRequestState> =
    Cache::new("connection_logout_request", Duration::from_secs(600));
