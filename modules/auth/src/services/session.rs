//! `SessionService`: signed-in browsers.
//!
//! A session is created by the sign-in flow
//! ([`SignInService`](crate::services::sign_in::SignInService)) once its
//! policy is satisfied; the browser holds its token, `auth.session` holds
//! the token's hash. A step-up moves its `authenticated_at` forward. It
//! ends when its member signs out, an administrator ends it, its member is
//! suspended or deleted, or it runs out: `idle_lifetime_secs` without a
//! request, or `absolute_lifetime_secs` after sign-in ([`SessionConfig`]).
//! An ended session's row is deleted and [`SessionRevoked`] announces it.
//!
//! Resolving a token reads [`SESSION_CACHE`] first; a miss reads the row,
//! records the request in `last_seen_at`, and caches the session for 60 s.

use crate::config::SessionConfig;
use crate::entities::db::session::{
    AuthMethods, DeleteExpiredSessions, DeleteOtherSessionsOfMember, DeleteSession,
    DeleteSessionsOfMember, DeletedSession, FindSession, FindSessionByTokenHash, InsertSession,
    ListSessionsOfMember, Reauthenticate, SessionEntity, TouchSession,
};
use crate::entities::redis::session::{CachedSession, SESSION_CACHE};
use crate::events::audit::SESSION_REVOKED;
use crate::events::session::{RevocationReason, SessionRevoked};
use crate::permissions::{ReadSessions, WriteSessions};
use crate::utils::method;
use crate::utils::time::{from_unix_ms, instant, unix_ms, utc};
use crate::utils::token::{self, SESSION_PREFIX};
use anyhow::anyhow;
use base::Error;
use base::entities::redis::RedisDb;
use base::events::audit::{AuditRecord, AuditRecorded};
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::services::access::{Allowed, Guard, MemberObject, SelfOr};
use membership::services::resolver::PermissionResolver;
use rebac::{AuthMethod, Caller, IsSelf, Subject};
use std::net::IpAddr;
use std::time::{Duration, SystemTime};
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::iggy::Publisher;

/// The most characters of a user agent a session keeps.
const USER_AGENT_MAX_CHARS: usize = 512;

/// Creates, resolves, lists and ends sessions.
#[derive(Clone)]
pub struct SessionService {
    db: Db<PgSource, ReadWrite>,
    redis: RedisDb<ReadWrite>,
    publisher: Publisher,
    config: ConfigLoader,
}

impl SessionService {
    pub const fn new(
        db: Db<PgSource, ReadWrite>,
        redis: RedisDb<ReadWrite>,
        publisher: Publisher,
        config: ConfigLoader,
    ) -> Self {
        Self {
            db,
            redis,
            publisher,
            config,
        }
    }
}

/// A session, as its member sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionView {
    pub id: Uuid,
    pub member: MemberId,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC. At most a minute behind the last request.
    pub last_seen_at: PrimitiveDateTime,
    /// UTC.
    pub expires_at: PrimitiveDateTime,
    /// UTC.
    pub authenticated_at: PrimitiveDateTime,
    pub methods: Vec<AuthMethod>,
    pub ip: Option<IpAddr>,
    pub user_agent: Option<String>,
}

impl From<SessionEntity> for SessionView {
    fn from(row: SessionEntity) -> Self {
        Self {
            id: row.id,
            member: row.member_id,
            created_at: row.created_at,
            last_seen_at: row.last_seen_at,
            expires_at: row.expires_at,
            authenticated_at: row.authenticated_at,
            methods: row.auth_methods.0,
            ip: row.ip,
            user_agent: row.user_agent,
        }
    }
}

type Res = PermissionResolver;

/// Sign `member` in, having proven who they are with `methods`. Not exposed
/// over RPC: the login flow (#24) calls it once its policy is satisfied.
///
/// `InvalidInput` if `methods` is empty or holds
/// [`AuthMethod::ServiceSecret`]; `NotFound` for an unknown member. The
/// member's state is not checked: authenticating a request is.
pub struct CreateSession {
    pub member: MemberId,
    pub methods: Vec<AuthMethod>,
    /// As the web server saw the browser.
    pub ip: Option<IpAddr>,
    /// Kept up to its first 512 characters.
    pub user_agent: Option<String>,
}

/// A new session and the token its browser keeps. The token is shown only
/// here.
pub struct CreatedSession {
    pub session: SessionView,
    pub token: String,
}

/// The live session `token` names, if any. Unguarded: for the
/// authentication path only.
pub struct ResolveSession {
    pub token: String,
}

/// A live session, as the authentication path needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSession {
    pub id: Uuid,
    pub member: MemberId,
    pub authenticated_at: SystemTime,
    pub methods: Vec<AuthMethod>,
}

/// Record activity on session `id` from an application exchanging or
/// refreshing tokens bound to it, if it is live; whether it is.
/// Unguarded: for `connection`'s token endpoint.
pub struct KeepSessionAlive {
    pub id: Uuid,
}

/// Record that the member of `session` proved who they are again, now, with
/// `methods`. Not exposed over RPC: the sign-in flow calls it when a
/// step-up completes.
///
/// `InvalidInput` for `methods` [`CreateSession`] would refuse; `NotFound`
/// if the member has no such session.
pub struct RefreshAuthentication {
    pub session: Uuid,
    pub member: MemberId,
    pub methods: Vec<AuthMethod>,
}

/// The live sessions of the guard's member, newest first.
pub struct ListSessions {
    pub guard: Guard<MemberObject, SelfOr<ReadSessions, MemberObject>>,
}

/// End one of the caller's own sessions. `NotFound` if the caller has no
/// such session.
pub struct RevokeSession {
    pub guard: Guard<MemberObject, IsSelf<Res>>,
    pub session: Uuid,
}

/// End every session of the caller except the one the call was made with.
/// Answers how many ended.
pub struct RevokeOtherSessions {
    pub guard: Guard<MemberObject, IsSelf<Res>>,
}

/// End every session of a member. Answers how many ended.
pub struct RevokeMemberSessions {
    pub guard: Guard<MemberObject, Allowed<WriteSessions, MemberObject>>,
}

/// End the session `caller` authenticated with. Unguarded beyond the
/// caller itself (only the authentication path mints one, so holding it
/// proves the session): for `connection`'s end-session endpoint. Answers
/// whether it was live; `InvalidInput` for a service account.
pub struct EndCallerSession {
    pub caller: Caller,
}

/// End every session of `member` but `except`, for `reason`. Unguarded:
/// for the hooks that react to the member's lifecycle, and the services
/// that change its credentials. Idempotent; answers how many ended.
pub struct EndMemberSessions {
    pub member: MemberId,
    /// The session to keep: the one a credential was changed in.
    pub except: Option<Uuid>,
    pub reason: RevocationReason,
    /// Who ended them; `None` when the system did.
    pub actor: Option<Caller>,
}

/// Delete every session that ran out by `now`. Unguarded: for the cleanup
/// job. Answers how many ended.
pub struct ExpireSessions {
    pub now: SystemTime,
}

fn out_of_range() -> Error {
    Error::Io(anyhow!("time out of range"))
}

/// `at` plus `secs`; `None` past the dates `time` represents.
fn after(at: PrimitiveDateTime, secs: u64) -> Option<PrimitiveDateTime> {
    at.checked_add(time::Duration::try_from(Duration::from_secs(secs)).ok()?)
}

/// Whether a session that ends at `expires_at` and was last seen at
/// `last_seen_at` is still live at `now`, given the idle lifetime `idle`.
pub(crate) fn is_live(
    expires_at: PrimitiveDateTime,
    last_seen_at: PrimitiveDateTime,
    now: PrimitiveDateTime,
    idle: time::Duration,
) -> bool {
    now < expires_at
        && last_seen_at
            .checked_add(idle)
            .is_none_or(|idle_end| now < idle_end)
}

/// The idle lifetime of `config`.
fn idle(config: &SessionConfig) -> time::Duration {
    time::Duration::try_from(Duration::from_secs(config.idle_lifetime_secs))
        .unwrap_or(time::Duration::MAX)
}

/// The cached session, if every field converts.
fn from_cache(cached: CachedSession) -> Option<ResolvedSession> {
    Some(ResolvedSession {
        id: cached.session_id,
        member: MemberId(cached.member_id),
        authenticated_at: from_unix_ms(cached.authenticated_at_unix_ms)?,
        methods: cached
            .methods
            .iter()
            .map(|name| method::from_name(name))
            .collect::<Option<_>>()?,
    })
}

impl SessionService {
    async fn session_config(&self) -> Result<SessionConfig, Error> {
        self.config
            .process(LoadConfig::<SessionConfig>::new())
            .await
    }

    /// Forget `deleted` sessions in the cache, announce them and, unless
    /// they ran out, record that `actor` ended them; answers how many there
    /// were.
    async fn announce(
        &self,
        deleted: Vec<DeletedSession>,
        reason: RevocationReason,
        actor: Option<&Caller>,
    ) -> Result<u64, Error> {
        for session in &deleted {
            if let Err(error) = self
                .redis
                .process(SESSION_CACHE.remove(&session.token_hash))
                .await
            {
                // The entry expires within a minute anyway.
                tracing::error!(%error, session = %session.id, "could not drop a cached session");
            }
        }
        let count = u64::try_from(deleted.len()).unwrap_or(u64::MAX);
        let records = audit_reason(reason).map(|name| {
            deleted
                .iter()
                .map(|session| {
                    let record = AuditRecord::new(SESSION_REVOKED);
                    let record = match actor {
                        Some(caller) => record.caller(caller),
                        None => record,
                    };
                    AuditRecorded::from(
                        record
                            .subject(Subject::Member(session.member_id.0))
                            .detail("session_id", session.id.to_string())
                            .detail("reason", name),
                    )
                })
                .collect::<Vec<_>>()
        });
        self.publisher
            .publish_batch(deleted.into_iter().map(|session| SessionRevoked {
                session_id: session.id,
                member_id: session.member_id.0,
                reason,
            }))
            .await?;
        if let Some(records) = records {
            self.publisher.publish_batch(records).await?;
        }
        Ok(count)
    }
}

/// How the audit log names `reason`; `None` for sessions that ran out,
/// which are not recorded.
const fn audit_reason(reason: RevocationReason) -> Option<&'static str> {
    match reason {
        RevocationReason::ByMember => Some("by_member"),
        RevocationReason::ByAdministrator => Some("by_administrator"),
        RevocationReason::MemberSuspended => Some("member_suspended"),
        RevocationReason::MemberDeleted => Some("member_deleted"),
        RevocationReason::PasswordChanged => Some("password_changed"),
        RevocationReason::Expired => None,
    }
}

impl Processor<CreateSession> for SessionService {
    type Output = CreatedSession;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: CreateSession) -> Result<CreatedSession, Error> {
        if input.methods.is_empty() || input.methods.contains(&AuthMethod::ServiceSecret) {
            return Err(Error::InvalidInput);
        }
        let config = self.session_config().await?;
        let at = utc(SystemTime::now()).ok_or_else(out_of_range)?;
        let expires_at = after(at, config.absolute_lifetime_secs).ok_or_else(out_of_range)?;
        let user_agent = input.user_agent.map(|mut agent| {
            if let Some((end, _)) = agent.char_indices().nth(USER_AGENT_MAX_CHARS) {
                agent.truncate(end);
            }
            agent
        });
        let token = token::generate(SESSION_PREFIX);
        let row = self
            .db
            .process(InsertSession {
                id: Uuid::now_v7(),
                token_hash: token::hash(&token),
                member_id: input.member,
                at,
                expires_at,
                auth_methods: AuthMethods(input.methods),
                ip: input.ip,
                user_agent,
            })
            .await
            .map_err(|error| match &error {
                sqlx::Error::Database(db) if db.is_foreign_key_violation() => Error::NotFound,
                _ => Error::from(error),
            })?;
        Ok(CreatedSession {
            session: row.into(),
            token,
        })
    }
}

impl Processor<ResolveSession> for SessionService {
    type Output = Option<ResolvedSession>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ResolveSession) -> Result<Option<ResolvedSession>, Error> {
        let hash = token::hash(&input.token);
        let now = utc(SystemTime::now()).ok_or_else(out_of_range)?;
        if let Some(cached) = self.redis.process(SESSION_CACHE.get(&hash)).await? {
            if cached.expires_at_unix_ms <= unix_ms(now) {
                return Ok(None);
            }
            if let Some(resolved) = from_cache(cached) {
                return Ok(Some(resolved));
            }
        }
        let Some(row) = self
            .db
            .process(FindSessionByTokenHash { token_hash: hash })
            .await?
        else {
            return Ok(None);
        };
        let config = self.session_config().await?;
        if !is_live(row.expires_at, row.last_seen_at, now, idle(&config)) {
            // The cleanup job deletes it.
            return Ok(None);
        }
        self.db
            .process(TouchSession {
                id: row.id,
                at: now,
            })
            .await?;
        let methods = row.auth_methods.0;
        self.redis
            .process(
                SESSION_CACHE.put(
                    &hash,
                    CachedSession {
                        session_id: row.id,
                        member_id: row.member_id.0,
                        authenticated_at_unix_ms: unix_ms(row.authenticated_at),
                        expires_at_unix_ms: unix_ms(row.expires_at),
                        methods: methods
                            .iter()
                            .map(|&m| method::name(m).to_owned())
                            .collect(),
                    },
                ),
            )
            .await?;
        Ok(Some(ResolvedSession {
            id: row.id,
            member: row.member_id,
            authenticated_at: instant(row.authenticated_at),
            methods,
        }))
    }
}

impl Processor<KeepSessionAlive> for SessionService {
    type Output = bool;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: KeepSessionAlive) -> Result<bool, Error> {
        let now = utc(SystemTime::now()).ok_or_else(out_of_range)?;
        let Some(row) = self.db.process(FindSession { id: input.id }).await? else {
            return Ok(false);
        };
        if !is_live(
            row.expires_at,
            row.last_seen_at,
            now,
            idle(&self.session_config().await?),
        ) {
            return Ok(false);
        }
        self.db
            .process(TouchSession {
                id: row.id,
                at: now,
            })
            .await?;
        Ok(true)
    }
}

impl Processor<RefreshAuthentication> for SessionService {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: RefreshAuthentication) -> Result<(), Error> {
        if input.methods.is_empty() || input.methods.contains(&AuthMethod::ServiceSecret) {
            return Err(Error::InvalidInput);
        }
        let token_hash = self
            .db
            .process(Reauthenticate {
                id: input.session,
                member_id: input.member,
                at: utc(SystemTime::now()).ok_or_else(out_of_range)?,
                auth_methods: AuthMethods(input.methods),
            })
            .await?
            .ok_or(Error::NotFound)?;
        // The cached copy still carries the old `authenticated_at`.
        self.redis
            .process(SESSION_CACHE.remove(&token_hash))
            .await?;
        Ok(())
    }
}

impl Processor<ListSessions> for SessionService {
    type Output = Vec<SessionView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ListSessions) -> Result<Vec<SessionView>, Error> {
        let member_id = input.guard.subject().object.0;
        let config = self.session_config().await?;
        let now = utc(SystemTime::now()).ok_or_else(out_of_range)?;
        let idle = idle(&config);
        let rows = self.db.process(ListSessionsOfMember { member_id }).await?;
        Ok(rows
            .into_iter()
            .filter(|row| is_live(row.expires_at, row.last_seen_at, now, idle))
            .map(SessionView::from)
            .collect())
    }
}

impl Processor<RevokeSession> for SessionService {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: RevokeSession) -> Result<(), Error> {
        let action = input.guard.subject();
        let member_id = action.object.0;
        let token_hash = self
            .db
            .process(DeleteSession {
                id: input.session,
                member_id,
            })
            .await?
            .ok_or(Error::NotFound)?;
        let deleted = DeletedSession {
            id: input.session,
            member_id,
            token_hash,
        };
        self.announce(
            vec![deleted],
            RevocationReason::ByMember,
            Some(&action.caller),
        )
        .await?;
        Ok(())
    }
}

impl Processor<EndCallerSession> for SessionService {
    type Output = bool;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: EndCallerSession) -> Result<bool, Error> {
        let Subject::Member(member) = input.caller.subject() else {
            return Err(Error::InvalidInput);
        };
        let id = input.caller.credential();
        let member_id = MemberId(member);
        let Some(token_hash) = self.db.process(DeleteSession { id, member_id }).await? else {
            return Ok(false);
        };
        let deleted = DeletedSession {
            id,
            member_id,
            token_hash,
        };
        self.announce(
            vec![deleted],
            RevocationReason::ByMember,
            Some(&input.caller),
        )
        .await?;
        Ok(true)
    }
}

impl Processor<RevokeOtherSessions> for SessionService {
    type Output = u64;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: RevokeOtherSessions) -> Result<u64, Error> {
        let action = input.guard.subject();
        let deleted = self
            .db
            .process(DeleteOtherSessionsOfMember {
                member_id: action.object.0,
                keep: action.caller.credential(),
            })
            .await?;
        self.announce(deleted, RevocationReason::ByMember, Some(&action.caller))
            .await
    }
}

impl Processor<RevokeMemberSessions> for SessionService {
    type Output = u64;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: RevokeMemberSessions) -> Result<u64, Error> {
        let action = input.guard.subject();
        let member_id = action.object.0;
        let deleted = self
            .db
            .process(DeleteSessionsOfMember { member_id })
            .await?;
        self.announce(
            deleted,
            RevocationReason::ByAdministrator,
            Some(&action.caller),
        )
        .await
    }
}

impl Processor<EndMemberSessions> for SessionService {
    type Output = u64;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: EndMemberSessions) -> Result<u64, Error> {
        let deleted = match input.except {
            Some(keep) => {
                self.db
                    .process(DeleteOtherSessionsOfMember {
                        member_id: input.member,
                        keep,
                    })
                    .await?
            }
            None => {
                self.db
                    .process(DeleteSessionsOfMember {
                        member_id: input.member,
                    })
                    .await?
            }
        };
        self.announce(deleted, input.reason, input.actor.as_ref())
            .await
    }
}

impl Processor<ExpireSessions> for SessionService {
    type Output = u64;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ExpireSessions) -> Result<u64, Error> {
        let config = self.session_config().await?;
        let now = utc(input.now).ok_or_else(out_of_range)?;
        let idle_before = now
            .checked_sub(idle(&config))
            .unwrap_or(PrimitiveDateTime::MIN);
        let deleted = self
            .db
            .process(DeleteExpiredSessions { now, idle_before })
            .await?;
        self.announce(deleted, RevocationReason::Expired, None)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn a_session_lives_until_its_end_or_its_idle_limit() {
        let idle = time::Duration::days(7);
        let last_seen = datetime!(2026-12-01 00:00);
        let expires = datetime!(2026-12-30 00:00);
        let just_before = time::Duration::nanoseconds(1);

        assert!(is_live(expires, expires, expires - just_before, idle));
        assert!(!is_live(expires, expires, expires, idle));

        let idle_end = last_seen + idle;
        assert!(is_live(expires, last_seen, idle_end - just_before, idle));
        assert!(!is_live(expires, last_seen, idle_end, idle));
    }
}
