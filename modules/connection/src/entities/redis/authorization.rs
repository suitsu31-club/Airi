//! The authorization endpoint's state in Redis: the requests waiting for a
//! sign-in or consent ([`REQUESTS`]), the authorization codes waiting to be
//! redeemed ([`CODES`]), and the codes already spent ([`ClaimCode`],
//! [`FindSpentCode`]), so a reused code is told apart from an unknown one.

use crate::utils::token::TokenHash;
use kanau::{RkyvMessageDe, RkyvMessageSer};
use redis::RedisError;
use redis::aio::ConnectionLike;
use std::time::Duration;
use uuid::Uuid;
use wakuwaku::entity::redis::collection::cache::Cache;
use wakuwaku::entity::redis::{Name, RedisSource};
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// A validated authorization request, between `/authorize` and the code.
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
pub struct RequestState {
    pub application_id: Uuid,
    /// Exactly as the client sent it; one of its registered URIs.
    pub redirect_uri: String,
    /// Sorted and deduplicated; includes `openid`.
    pub scopes: Vec<String>,
    pub state: Option<String>,
    pub nonce: Option<String>,
    /// The S256 PKCE challenge. `None`: the client is exempt from PKCE and
    /// sent none.
    pub code_challenge: Option<String>,
    /// `prompt=none`: never show a page; fail at the client instead.
    pub prompt_none: bool,
    /// `prompt=login` (or `select_account`): authenticate again.
    pub prompt_login: bool,
    /// `prompt=consent`: ask for consent even if it was given.
    pub prompt_consent: bool,
    pub max_age_secs: Option<u64>,
    pub login_hint: Option<String>,
    /// When `/authorize` accepted it, in Unix milliseconds.
    pub created_at_unix_ms: i64,
    /// The member who consented to this very request.
    pub consented_by: Option<Uuid>,
}

/// Each request by the hash of its ID (`azr_…`); it lives 10 minutes from
/// when it was last written. Issuing a code or failing removes it.
///
/// rkyv bodies have no schema evolution: bump the suffix whenever the layout
/// changes, so entries written before an upgrade are not found.
pub const REQUESTS: Cache<TokenHash, RequestState> = Cache::new(
    "connection_authorization_request_v2",
    Duration::from_secs(600),
);

/// What an authorization code grants, once redeemed with its verifier.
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
pub struct CodeState {
    /// Every token issued from this code carries it, so a reused code
    /// revokes them.
    pub grant_id: Uuid,
    pub application_id: Uuid,
    pub redirect_uri: String,
    /// The S256 PKCE challenge. `None`: the client is exempt from PKCE and
    /// sent none.
    pub code_challenge: Option<String>,
    pub scopes: Vec<String>,
    pub nonce: Option<String>,
    pub member_id: Uuid,
    pub session_id: Uuid,
    /// When the member last authenticated, in Unix milliseconds.
    pub auth_time_unix_ms: i64,
    /// [`method::name`](auth::utils::method::name)s of the methods they
    /// authenticated with.
    pub auth_methods: Vec<String>,
}

/// Each code by the hash of its value (`azc_…`); a code lives 60 seconds.
/// As for [`REQUESTS`], bump the suffix whenever the layout changes.
pub const CODES: Cache<TokenHash, CodeState> =
    Cache::new("connection_authorization_code_v2", Duration::from_secs(60));

/// How long a spent code is remembered: longer than a code lives.
const SPENT_CODE_TTL_MS: u64 = 600_000;

/// A spent authorization code: a key holding its grant's ID.
#[derive(Debug, Clone, Copy)]
pub struct SpentCode;

impl Entity for SpentCode {}

fn spent_code_key(hash: &TokenHash) -> Vec<u8> {
    let mut name = b"connection_spent_code:".to_vec();
    hash.write_name(&mut name);
    name
}

/// Mark the code hashed as `hash` spent for 10 minutes, unless it is
/// already. Outputs whether this call spent it, so of two concurrent
/// redemptions exactly one wins.
#[derive(Debug, Clone, Copy)]
pub struct ClaimCode {
    pub hash: TokenHash,
    pub grant: Uuid,
}

impl Query for ClaimCode {
    type Effect = Write<SpentCode>;
}

impl<C> Execute<RedisSource<C>> for ClaimCode
where
    C: ConnectionLike + Clone + Send + Sync,
{
    type Output = bool;
    type Error = RedisError;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut C) -> Result<bool, RedisError> {
        redis::cmd("SET")
            .arg(spent_code_key(&self.hash))
            .arg(self.grant.to_string())
            .arg("NX")
            .arg("PX")
            .arg(SPENT_CODE_TTL_MS)
            .query_async(conn)
            .await
    }
}

/// The grant of the spent code hashed as `hash`; `None` if it isn't spent.
#[derive(Debug, Clone, Copy)]
pub struct FindSpentCode {
    pub hash: TokenHash,
}

impl Query for FindSpentCode {
    type Effect = Read<SpentCode>;
}

impl<C> Execute<RedisSource<C>> for FindSpentCode
where
    C: ConnectionLike + Clone + Send + Sync,
{
    type Output = Option<Uuid>;
    type Error = RedisError;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut C) -> Result<Option<Uuid>, RedisError> {
        let grant: Option<String> = redis::cmd("GET")
            .arg(spent_code_key(&self.hash))
            .query_async(conn)
            .await?;
        Ok(grant.and_then(|grant| Uuid::parse_str(&grant).ok()))
    }
}
