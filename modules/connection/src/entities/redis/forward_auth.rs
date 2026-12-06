//! Forward-auth's state in Redis: the handshake codes waiting to be
//! redeemed on a protected host ([`CODES`]), the grants a protected host's
//! cookie stands for ([`GRANTS`]), and the decisions taken on them
//! ([`DECISIONS`]).

use crate::utils::token::TokenHash;
use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::time::Duration;
use uuid::Uuid;
use wakuwaku::entity::redis::collection::cache::Cache;

/// What a handshake code grants once its protected host redeems it.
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
pub struct ProxyCode {
    pub session_id: Uuid,
    pub member_id: Uuid,
    pub application_id: Uuid,
    /// The protected host, as browsers send it in `Host`.
    pub host: String,
    /// The [`TokenHash`] of the handshake state the browser keeps on the
    /// host: only that browser may redeem the code.
    pub state_hash: [u8; 32],
    /// Where the browser goes once the cookie is set: the URL it asked for.
    pub target: String,
}

/// Each code by the hash of its value (`fwc_…`); a code lives 60 seconds
/// and is redeemed once.
pub const CODES: Cache<TokenHash, ProxyCode> =
    Cache::new("connection_proxy_code", Duration::from_secs(60));

/// What the cookie of a protected host stands for: a member's session,
/// admitted to the application protecting the host.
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
pub struct ProxyGrant {
    pub session_id: Uuid,
    pub member_id: Uuid,
    pub application_id: Uuid,
    /// The protected host it was issued for.
    pub host: String,
}

/// Each grant by the hash of its token (`fwd_…`). It lives a day from when
/// a decision was last taken on it, and ends earlier with its session.
pub const GRANTS: Cache<TokenHash, ProxyGrant> =
    Cache::new("connection_proxy_grant", Duration::from_secs(86_400));

/// Who a reverse proxy is told the member is, as the identity headers
/// carry it.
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
pub struct ProxyIdentity {
    pub member_id: Uuid,
    pub username: Option<String>,
    /// The display name, else the username.
    pub name: Option<String>,
    /// The primary contact address, only once verified.
    pub email: Option<String>,
    /// The slugs of the member's effective groups, sorted.
    pub groups: Vec<String>,
}

/// A grant found valid: its session live and the application admitting
/// its member.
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
pub struct ProxyDecision {
    /// The host the grant is for.
    pub host: String,
    pub identity: ProxyIdentity,
}

/// How long a decision holds: how long a revoked session, a changed access
/// rule or profile may take to reach the proxied applications.
pub const DECISION_TTL: Duration = Duration::from_secs(30);

/// Each grant's latest decision by the hash of its token, for
/// [`DECISION_TTL`].
pub const DECISIONS: Cache<TokenHash, ProxyDecision> =
    Cache::new("connection_proxy_decision", DECISION_TTL);
