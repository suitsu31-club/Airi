//! `PasswordService`: passwords, set by a signed-in member and checked in
//! the sign-in flow.
//!
//! A member sets its first password, or a new one, only after
//! authenticating within
//! [`STEP_UP_MAX_AGE_SECS`](crate::services::STEP_UP_MAX_AGE_SECS). Setting
//! one ends every other session of the member and publishes
//! [`PasswordChanged`]. A forgotten password is reset the same way: the
//! member signs in with a mailed code
//! ([`email_code`](crate::services::email_code)), which also satisfies the
//! step-up, and sets a new one.
//!
//! Checking a password follows the flow's sequence: [`BeginAttempt`],
//! check, [`ReportFactor`]. When the flow has identified nobody, or the
//! member has no password, the typed password is hashed all the same, so
//! the answer takes as long as for a member with one.
//!
//! Hashes are Argon2id under `@auth/password` ([`PasswordConfig`]); a
//! successful check rewrites a hash made under other parameters. At most
//! one hash per CPU runs at a time, so a burst of attempts queues instead
//! of taking a hash's memory each.

use crate::config::PasswordConfig;
use crate::entities::db::password::{FindPassword, RehashPassword, SetPassword};
use crate::events::credential::PasswordChanged;
use crate::events::session::RevocationReason;
use crate::services::session::{EndMemberSessions, SessionService};
use crate::services::sign_in::{
    BeginAttempt, Outcome, ReportFactor, Reported, SignInError, SignInService,
};
use crate::services::{OwnGuard, SteppedUpGuard, now_utc};
use crate::utils::method::SignInMethod;
use crate::utils::password::{self, RuleError};
use crate::utils::time::unix_ms;
use anyhow::anyhow;
use argon2::Params;
use base::Error;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use std::net::IpAddr;
use std::num::NonZeroUsize;
use std::sync::Arc;
use time::PrimitiveDateTime;
use tokio::sync::Semaphore;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::iggy::Publisher;

/// The most bytes of a typed password checked: [`password::MAX_CHARS`]
/// characters of up to four bytes each. A longer one can't have been set.
const MAX_TYPED_BYTES: usize = 1024;

/// Sets passwords and checks them in the sign-in flow.
#[derive(Clone)]
pub struct PasswordService {
    db: Db<PgSource, ReadWrite>,
    config: ConfigLoader,
    publisher: Publisher,
    sessions: SessionService,
    sign_in: SignInService,
    /// One permit per CPU: the hashes that may run at once.
    hashing: Arc<Semaphore>,
}

impl PasswordService {
    pub fn new(
        db: Db<PgSource, ReadWrite>,
        config: ConfigLoader,
        publisher: Publisher,
        sessions: SessionService,
        sign_in: SignInService,
    ) -> Self {
        let cpus = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
        Self {
            db,
            config,
            publisher,
            sessions,
            sign_in,
            hashing: Arc::new(Semaphore::new(cpus)),
        }
    }
}

/// Why a password operation was refused.
#[derive(Debug, thiserror::Error)]
pub enum PasswordError {
    /// The new password breaks `@auth/password`'s rule.
    #[error(transparent)]
    Rule(#[from] RuleError),
    #[error(transparent)]
    SignIn(#[from] SignInError),
    #[error(transparent)]
    Internal(#[from] Error),
}

impl From<sqlx::Error> for PasswordError {
    fn from(error: sqlx::Error) -> Self {
        Self::Internal(error.into())
    }
}

impl From<PasswordError> for tonic::Status {
    fn from(error: PasswordError) -> Self {
        match error {
            PasswordError::Rule(rule) => tonic::Status::invalid_argument(rule.to_string()),
            PasswordError::SignIn(error) => error.into(),
            PasswordError::Internal(error) => error.into(),
        }
    }
}

/// Set the guard's member's password, the first or a new one, and end
/// every other session of the member. Answers how many ended.
/// [`PasswordError::Rule`] when `password` breaks `@auth/password`'s rule.
pub struct SetMemberPassword {
    pub guard: SteppedUpGuard,
    pub password: String,
}

/// When the guard's member last set its password; `None` if it has none.
pub struct FindPasswordChange {
    pub guard: OwnGuard,
}

/// Check `password` against the member `flow` identified, and report it to
/// the flow. `ip` is the visitor's address, as the web server saw it.
pub struct CheckPassword {
    pub flow: String,
    pub password: String,
    pub ip: IpAddr,
}

/// `@auth/password`'s parameters can't hash anything.
fn bad_parameters(error: argon2::Error) -> Error {
    Error::BusinessPanic(anyhow!(
        "@auth/password has parameters Argon2 refuses: {error}"
    ))
}

fn hash_failure(error: argon2::password_hash::Error) -> Error {
    Error::BusinessPanic(anyhow!("hashing a password failed: {error}"))
}

/// Logs a refusal at `debug` and a failure at `error`, like the sign-in
/// flow; the flow logs its own.
fn logged<T>(result: Result<T, PasswordError>) -> Result<T, PasswordError> {
    match &result {
        Err(PasswordError::Internal(error)) => {
            tracing::error!(%error, "a password operation failed");
        }
        Err(PasswordError::Rule(refusal)) => {
            tracing::debug!(%refusal, "refused a password");
        }
        Err(PasswordError::SignIn(_)) | Ok(_) => {}
    }
    result
}

impl PasswordService {
    async fn password_config(&self) -> Result<PasswordConfig, Error> {
        self.config
            .process(LoadConfig::<PasswordConfig>::new())
            .await
    }

    /// Run `work`, which hashes, on a blocking thread once a permit is
    /// free.
    async fn hashing<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, Error> {
        let _permit = self
            .hashing
            .acquire()
            .await
            .map_err(|error| Error::Io(error.into()))?;
        tokio::task::spawn_blocking(work)
            .await
            .map_err(|error| Error::Io(error.into()))
    }

    async fn set(&self, input: SetMemberPassword) -> Result<u64, PasswordError> {
        let action = input.guard.subject();
        let member = action.object.0;
        let config = self.password_config().await?;
        password::check_rule(&input.password, &config)?;
        let params = password::params(&config).map_err(bad_parameters)?;
        let typed = input.password;
        let hash = self
            .hashing(move || password::hash(&typed, params))
            .await?
            .map_err(hash_failure)?;
        let at = now_utc()?;
        self.db
            .process(SetPassword {
                member_id: member,
                hash,
                at,
            })
            .await
            .map_err(|error| match &error {
                sqlx::Error::Database(db) if db.is_foreign_key_violation() => Error::NotFound,
                _ => Error::from(error),
            })?;
        let sessions_ended = self
            .sessions
            .process(EndMemberSessions {
                member,
                except: Some(action.caller.credential()),
                reason: RevocationReason::PasswordChanged,
            })
            .await?;
        self.publisher
            .publish(PasswordChanged {
                member_id: member.0,
                changed_at_unix_ms: unix_ms(at),
                sessions_ended,
            })
            .await
            .map_err(Error::from)?;
        Ok(sessions_ended)
    }

    async fn check(&self, input: CheckPassword) -> Result<Reported, PasswordError> {
        if input.password.len() > MAX_TYPED_BYTES {
            return Err(Error::InvalidInput.into());
        }
        let attempt = self
            .sign_in
            .process(BeginAttempt {
                flow: input.flow,
                method: SignInMethod::Password,
                ip: input.ip,
            })
            .await?;
        let params = password::params(&self.password_config().await?).map_err(bad_parameters)?;
        let stored = match attempt.member() {
            Some(member_id) => self.db.process(FindPassword { member_id }).await?,
            None => None,
        };
        let outcome = match stored {
            Some(row) => {
                self.verify(row.member_id, row.hash, input.password, params)
                    .await?
            }
            None => {
                // As slow as checking a password, so nobody learns that
                // there was none to check.
                let typed = input.password;
                self.hashing(move || password::hash(&typed, params))
                    .await?
                    .map_err(hash_failure)?;
                Outcome::Failed
            }
        };
        Ok(self
            .sign_in
            .process(ReportFactor { attempt, outcome })
            .await?)
    }

    /// Check `typed` against `member`'s `stored` hash, and rewrite the hash
    /// under `params` when it passes and was made under others.
    async fn verify(
        &self,
        member: MemberId,
        stored: String,
        typed: String,
        params: Params,
    ) -> Result<Outcome, Error> {
        let rehash = password::needs_rehash(&stored, &params);
        let (verified, stored, rehashed) = self
            .hashing(move || {
                let verified = password::verify(&typed, &stored);
                let rehashed = (rehash && matches!(verified, Ok(true)))
                    .then(|| password::hash(&typed, params));
                (verified, stored, rehashed)
            })
            .await?;
        match verified {
            Ok(true) => {}
            Ok(false) => return Ok(Outcome::Failed),
            Err(error) => {
                tracing::error!(%error, member = %member.0, "a stored password hash can't be read");
                return Ok(Outcome::Failed);
            }
        }
        // The member is verified already: a hash that can't be rewritten
        // is only logged, and rewritten at a later sign-in.
        match rehashed.map(|new| new.map_err(hash_failure)) {
            Some(Ok(new)) => {
                let rewritten = self
                    .db
                    .process(RehashPassword {
                        member_id: member,
                        old: stored,
                        new,
                    })
                    .await;
                if let Err(error) = rewritten {
                    tracing::error!(%error, "could not rewrite a password hash");
                }
            }
            Some(Err(error)) => tracing::error!(%error, "could not rewrite a password hash"),
            None => {}
        }
        Ok(Outcome::Verified(member))
    }
}

impl Processor<SetMemberPassword> for PasswordService {
    type Output = u64;
    type Error = PasswordError;

    // No `err` here or below: `logged` reports refusals at `debug`.
    #[tracing::instrument(skip_all)]
    async fn process(&self, input: SetMemberPassword) -> Result<u64, PasswordError> {
        logged(self.set(input).await)
    }
}

impl Processor<FindPasswordChange> for PasswordService {
    type Output = Option<PrimitiveDateTime>;
    type Error = PasswordError;

    #[tracing::instrument(skip_all)]
    async fn process(
        &self,
        input: FindPasswordChange,
    ) -> Result<Option<PrimitiveDateTime>, PasswordError> {
        let member_id = input.guard.subject().object.0;
        let row = self.db.process(FindPassword { member_id }).await;
        logged(row.map_err(PasswordError::from)).map(|row| row.map(|row| row.changed_at))
    }
}

impl Processor<CheckPassword> for PasswordService {
    type Output = Reported;
    type Error = PasswordError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: CheckPassword) -> Result<Reported, PasswordError> {
        logged(self.check(input).await)
    }
}
