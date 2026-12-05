//! `TotpService`: the second factors a member keeps besides passkeys, a
//! TOTP authenticator and recovery codes, enrolled by a signed-in member
//! and checked in the sign-in flow.
//!
//! Enrolling takes two calls. The first draws a secret, keeps it in Redis
//! under the session ([`ENROLMENTS`], for
//! [`ENROLMENT_LIFETIME`](crate::entities::redis::totp::ENROLMENT_LIFETIME)) and
//! shows it, as the URI an app scans and as text; the second takes a code
//! from the app, and only a right one stores the authenticator, replacing
//! the member's last. Confirming also replaces the member's recovery codes
//! with [`recovery_code::COUNT`] new ones, shown only then; the member can
//! regenerate them at any time.
//!
//! A TOTP code works once: its step is stored, and a code of that step or
//! an earlier one is refused, the confirmation code included. A recovery
//! code is deleted when used. Either counts as a second factor only
//! ([`SignInMethod::second_factor_only`]): checking follows the flow's
//! sequence, [`BeginAttempt`], check against the member the flow already
//! identified, [`ReportFactor`].
//!
//! Every change needs an authentication within
//! [`STEP_UP_MAX_AGE_SECS`](crate::services::STEP_UP_MAX_AGE_SECS).

use crate::entities::db::recovery_code::{
    CountRecoveryCodes, DeleteRecoveryCodesOfMember, InsertRecoveryCodes, RecoveryCodeEntity,
    UseRecoveryCode,
};
use crate::entities::db::totp::{DeleteTotp, FindTotp, RecordTotpUse, SetTotp, TotpEntity};
use crate::entities::redis::SessionKey;
use crate::entities::redis::totp::{ENROLMENTS, PendingTotp};
use crate::events::audit::{RECOVERY_CODES_REGENERATED, TOTP_ENROLLED, TOTP_REMOVED};
use crate::services::sign_in::{
    BeginAttempt, Outcome, ReportFactor, Reported, SignInError, SignInService,
};
use crate::services::{OwnGuard, SteppedUpGuard, now_utc};
use crate::utils::method::SignInMethod;
use crate::utils::{recovery_code, totp};
use anyhow::anyhow;
use base::Error;
use base::config::SiteMetadataConfig;
use base::entities::redis::RedisDb;
use base::events::audit::{AuditAction, AuditRecord};
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::services::query::{FindMemberNames, MembershipQueryService};
use rebac::{Caller, Subject};
use sqlx::Postgres;
use std::net::IpAddr;
use std::time::SystemTime;
use time::PrimitiveDateTime;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::sqlx::transaction::{
    Either, Transaction, Tx, TxEnd, TxFlow, TxOutput, TxState,
};
use wakuwaku::entity::{Db, ReadWrite, tx_effect};
use wakuwaku::iggy::Publisher;

/// Enrols TOTP authenticators, keeps recovery codes, and checks both in the
/// sign-in flow.
#[derive(Clone)]
pub struct TotpService {
    db: Db<PgSource, ReadWrite>,
    redis: RedisDb<ReadWrite>,
    config: ConfigLoader,
    sign_in: SignInService,
    membership: MembershipQueryService,
    publisher: Publisher,
}

impl TotpService {
    pub const fn new(
        db: Db<PgSource, ReadWrite>,
        redis: RedisDb<ReadWrite>,
        config: ConfigLoader,
        sign_in: SignInService,
        membership: MembershipQueryService,
        publisher: Publisher,
    ) -> Self {
        Self {
            db,
            redis,
            config,
            sign_in,
            membership,
            publisher,
        }
    }
}

/// Why a TOTP or recovery-code operation was refused.
#[derive(Debug, thiserror::Error)]
pub enum TotpError {
    /// No enrolment waits for a code: none began, it ran out, or it was
    /// confirmed.
    #[error("no TOTP enrolment in progress")]
    NoEnrolment,
    /// The confirmation code is not the app's current one. The enrolment
    /// still waits.
    #[error("wrong TOTP code")]
    WrongCode,
    #[error(transparent)]
    SignIn(#[from] SignInError),
    #[error(transparent)]
    Internal(#[from] Error),
}

impl From<redis::RedisError> for TotpError {
    fn from(error: redis::RedisError) -> Self {
        Self::Internal(error.into())
    }
}

impl From<sqlx::Error> for TotpError {
    fn from(error: sqlx::Error) -> Self {
        Self::Internal(error.into())
    }
}

impl From<TotpError> for tonic::Status {
    fn from(error: TotpError) -> Self {
        match error {
            TotpError::NoEnrolment => {
                tonic::Status::failed_precondition("no TOTP enrolment in progress")
            }
            TotpError::WrongCode => tonic::Status::invalid_argument("wrong code"),
            TotpError::SignIn(error) => error.into(),
            TotpError::Internal(error) => error.into(),
        }
    }
}

/// Begin enrolling an authenticator for the guard's member, in the session
/// the call was made with. Beginning again replaces an enrolment in
/// progress.
pub struct StartTotpEnrolment {
    pub guard: SteppedUpGuard,
}

/// The secret an enrolment shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TotpEnrolment {
    /// The `otpauth://totp/…` URI to show as a QR code.
    pub uri: String,
    /// The secret in base32, to type into an app by hand.
    pub secret: String,
}

/// Finish the session's enrolment with `code`, the app's current code, and
/// replace the member's recovery codes. Answers the new codes, shown only
/// here. [`TotpError::WrongCode`] for another code.
pub struct ConfirmTotpEnrolment {
    pub guard: SteppedUpGuard,
    pub code: String,
}

/// Remove the guard's member's authenticator. `NotFound` if it has none.
/// Its recovery codes stay.
pub struct RemoveTotp {
    pub guard: SteppedUpGuard,
}

/// Replace the guard's member's recovery codes with new ones, and answer
/// them, shown only here.
pub struct RegenerateRecoveryCodes {
    pub guard: SteppedUpGuard,
}

/// The guard's member's authenticator and recovery codes.
pub struct FindSecondFactors {
    pub guard: OwnGuard,
}

/// A member's authenticator and recovery codes, without their secrets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecondFactors {
    /// UTC. When the authenticator was enrolled; `None` without one.
    pub totp_enrolled_at: Option<PrimitiveDateTime>,
    /// UTC. `None`: never used to sign in, or no authenticator.
    pub totp_last_used_at: Option<PrimitiveDateTime>,
    /// Unused recovery codes.
    pub recovery_codes_left: u64,
}

/// Check the TOTP `code` against the member `flow` identified, and report
/// it to the flow. `ip` is the visitor's address, as the web server saw it.
pub struct CheckTotp {
    pub flow: String,
    pub code: String,
    pub ip: IpAddr,
    /// The visitor's user agent, as the web server saw it.
    pub user_agent: Option<String>,
}

/// Check the recovery `code` against the member `flow` identified, using it
/// up when it passes, and report it to the flow. `ip` is the visitor's
/// address, as the web server saw it.
pub struct CheckRecoveryCode {
    pub flow: String,
    pub code: String,
    pub ip: IpAddr,
    /// The visitor's user agent, as the web server saw it.
    pub user_agent: Option<String>,
}

/// Seconds since the Unix epoch.
fn unix_secs() -> Result<u64, Error> {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .map_err(|_| Error::Io(anyhow!("time out of range")))
}

/// Fresh recovery codes for `member`: as shown, and as stored.
fn new_recovery_codes(member: MemberId) -> (Vec<String>, Vec<Vec<u8>>) {
    (0..recovery_code::COUNT)
        .map(|_| {
            let code = recovery_code::generate();
            let hash = recovery_code::hash(member.0, &code).to_vec();
            (recovery_code::display(&code), hash)
        })
        .unzip()
}

/// Logs a refusal at `debug` and a failure at `error`, like the sign-in
/// flow; the flow logs its own.
fn logged<T>(result: Result<T, TotpError>) -> Result<T, TotpError> {
    match &result {
        Err(TotpError::Internal(error)) => {
            tracing::error!(%error, "a TOTP or recovery-code operation failed");
        }
        Err(TotpError::SignIn(_)) | Ok(_) => {}
        Err(refusal) => tracing::debug!(%refusal, "refused a TOTP operation"),
    }
    result
}

impl TotpService {
    async fn start_enrolment(&self, input: StartTotpEnrolment) -> Result<TotpEnrolment, TotpError> {
        let action = input.guard.subject();
        let member = action.object.0;
        let names = self
            .membership
            .process(FindMemberNames { member })
            .await?
            .ok_or(Error::NotFound)?;
        let account = names.username.unwrap_or_else(|| member.0.to_string());
        let site = self
            .config
            .process(LoadConfig::<SiteMetadataConfig>::new())
            .await?;
        let secret = totp::generate_secret();
        let uri = totp::uri(&secret, &site.site_name, &account)
            .map_err(|error| Error::BusinessPanic(anyhow!("building a TOTP URI: {error}")))?;
        let enrolment = TotpEnrolment {
            uri,
            secret: totp::secret_base32(&secret),
        };
        self.redis
            .process(ENROLMENTS.put(
                &SessionKey(action.caller.credential()),
                PendingTotp { secret },
            ))
            .await?;
        Ok(enrolment)
    }

    async fn confirm_enrolment(
        &self,
        input: ConfirmTotpEnrolment,
    ) -> Result<Vec<String>, TotpError> {
        let action = input.guard.subject();
        let member = action.object.0;
        let session = SessionKey(action.caller.credential());
        let pending = self
            .redis
            .process(ENROLMENTS.get(&session))
            .await?
            .ok_or(TotpError::NoEnrolment)?;
        let step = totp::check(&pending.secret, &input.code, unix_secs()?)
            .and_then(|step| i64::try_from(step).ok())
            .ok_or(TotpError::WrongCode)?;
        // Of two confirmations at once, only the one that removes it goes
        // on.
        if !self.redis.process(ENROLMENTS.remove(&session)).await? {
            return Err(TotpError::NoEnrolment);
        }
        let (shown, hashes) = new_recovery_codes(member);
        self.replace(Replacement {
            member,
            totp: Some((pending.secret, step)),
            code_hashes: hashes,
            at: now_utc()?,
        })
        .await?;
        self.record(TOTP_ENROLLED, &action.caller, member).await?;
        Ok(shown)
    }

    async fn regenerate(&self, input: RegenerateRecoveryCodes) -> Result<Vec<String>, TotpError> {
        let action = input.guard.subject();
        let member = action.object.0;
        let (shown, hashes) = new_recovery_codes(member);
        self.replace(Replacement {
            member,
            totp: None,
            code_hashes: hashes,
            at: now_utc()?,
        })
        .await?;
        self.record(RECOVERY_CODES_REGENERATED, &action.caller, member)
            .await?;
        Ok(shown)
    }

    /// Record `action`, done by `caller` to its own `member`.
    async fn record(
        &self,
        action: AuditAction,
        caller: &Caller,
        member: MemberId,
    ) -> Result<(), Error> {
        AuditRecord::new(action)
            .caller(caller)
            .subject(Subject::Member(member.0))
            .publish(&self.publisher)
            .await
            .map_err(Error::from)
    }

    async fn replace(&self, replacement: Replacement) -> Result<(), Error> {
        match self
            .db
            .process(Transaction(ReplaceFlow::Start(replacement)))
            .await?
        {
            TxOutput::Committed(()) => Ok(()),
            TxOutput::RolledBack(error) => Err(error),
        }
    }

    async fn find(&self, input: FindSecondFactors) -> Result<SecondFactors, TotpError> {
        let member_id = input.guard.subject().object.0;
        let totp = self.db.process(FindTotp { member_id }).await?;
        let left = self.db.process(CountRecoveryCodes { member_id }).await?;
        Ok(SecondFactors {
            totp_enrolled_at: totp.as_ref().map(|row| row.created_at),
            totp_last_used_at: totp.and_then(|row| row.last_used_at),
            recovery_codes_left: u64::try_from(left).unwrap_or(0),
        })
    }

    async fn check_totp(&self, input: CheckTotp) -> Result<Reported, TotpError> {
        let attempt = self
            .sign_in
            .process(BeginAttempt {
                flow: input.flow,
                method: SignInMethod::Totp,
                ip: input.ip,
                user_agent: input.user_agent,
            })
            .await?;
        let outcome = match attempt.member() {
            Some(member) => self.verify_totp(member, &input.code).await?,
            None => Outcome::Failed,
        };
        Ok(self
            .sign_in
            .process(ReportFactor { attempt, outcome })
            .await?)
    }

    /// Check `code` against `member`'s authenticator, and record the step it
    /// used.
    async fn verify_totp(&self, member: MemberId, code: &str) -> Result<Outcome, Error> {
        let Some(row) = self.db.process(FindTotp { member_id: member }).await? else {
            return Ok(Outcome::Failed);
        };
        let Some(step) =
            totp::check(&row.secret, code, unix_secs()?).and_then(|step| i64::try_from(step).ok())
        else {
            return Ok(Outcome::Failed);
        };
        // Refuses a step used already, whether by an earlier sign-in or by
        // another one right now.
        let recorded = self
            .db
            .process(RecordTotpUse {
                member_id: member,
                secret: row.secret,
                step,
                at: now_utc()?,
            })
            .await?;
        Ok(if recorded {
            Outcome::Verified(member)
        } else {
            tracing::debug!(member = %member.0, "refused a TOTP code used already");
            Outcome::Failed
        })
    }

    async fn check_recovery_code(&self, input: CheckRecoveryCode) -> Result<Reported, TotpError> {
        let attempt = self
            .sign_in
            .process(BeginAttempt {
                flow: input.flow,
                method: SignInMethod::RecoveryCode,
                ip: input.ip,
                user_agent: input.user_agent,
            })
            .await?;
        let normalized = recovery_code::normalize(&input.code);
        let outcome = match (attempt.member(), normalized) {
            (Some(member), Some(normalized)) => {
                let used = self
                    .db
                    .process(UseRecoveryCode {
                        member_id: member,
                        code_hash: recovery_code::hash(member.0, &normalized).to_vec(),
                    })
                    .await?;
                if used {
                    Outcome::Verified(member)
                } else {
                    Outcome::Failed
                }
            }
            _ => Outcome::Failed,
        };
        Ok(self
            .sign_in
            .process(ReportFactor { attempt, outcome })
            .await?)
    }
}

/// What replacing a member's recovery codes stores, and the authenticator
/// enrolled with them.
struct Replacement {
    member: MemberId,
    /// The secret and the step of its confirmation code.
    totp: Option<(Vec<u8>, i64)>,
    code_hashes: Vec<Vec<u8>>,
    at: PrimitiveDateTime,
}

enum ReplaceFlow {
    Start(Replacement),
    End(TxEnd<ReplaceFlow>),
}

tx_effect! {
    enum ReplaceEffect { write TotpEntity, write RecoveryCodeEntity }
}

impl From<TxEnd<ReplaceFlow>> for ReplaceFlow {
    fn from(end: TxEnd<ReplaceFlow>) -> Self {
        Self::End(end)
    }
}

const fn rollback(error: Error) -> ReplaceFlow {
    ReplaceFlow::End(TxEnd::Rollback {
        output: error,
        report: (),
    })
}

impl TxFlow for ReplaceFlow {
    type Capability = ReplaceEffect;
    type Database = Postgres;
    type Commit = ();
    type Abort = Error;
    type Report = ();

    async fn step(mut tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let replacement = match state {
            Self::Start(replacement) => replacement,
            end @ Self::End(_) => return tx.end(end).await,
        };
        let member_id = replacement.member;
        if let Some((secret, step)) = replacement.totp {
            let (next, set) = tx
                .run(SetTotp {
                    member_id,
                    secret,
                    step,
                    at: replacement.at,
                })
                .await;
            tx = next;
            if let Err(error) = set {
                return tx.end(rollback(error.into())).await;
            }
        }
        let (next, deleted) = tx.run(DeleteRecoveryCodesOfMember { member_id }).await;
        tx = next;
        if let Err(error) = deleted {
            return tx.end(rollback(error.into())).await;
        }
        let (tx, inserted) = tx
            .run(InsertRecoveryCodes {
                member_id,
                code_hashes: replacement.code_hashes,
                at: replacement.at,
            })
            .await;
        let end = match inserted {
            Ok(()) => Self::End(TxEnd::Commit {
                output: (),
                report: (),
            }),
            Err(error) => rollback(error.into()),
        };
        tx.end(end).await
    }

    fn finished(self) -> Either<Self, TxEnd<Self>> {
        match self {
            Self::End(end) => Either::Right(end),
            state => Either::Left(state),
        }
    }
}

impl Processor<StartTotpEnrolment> for TotpService {
    type Output = TotpEnrolment;
    type Error = TotpError;

    // No `err` here or below: `logged` reports refusals at `debug`.
    #[tracing::instrument(skip_all)]
    async fn process(&self, input: StartTotpEnrolment) -> Result<TotpEnrolment, TotpError> {
        logged(self.start_enrolment(input).await)
    }
}

impl Processor<ConfirmTotpEnrolment> for TotpService {
    type Output = Vec<String>;
    type Error = TotpError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: ConfirmTotpEnrolment) -> Result<Vec<String>, TotpError> {
        logged(self.confirm_enrolment(input).await)
    }
}

impl Processor<RemoveTotp> for TotpService {
    type Output = ();
    type Error = TotpError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: RemoveTotp) -> Result<(), TotpError> {
        let action = input.guard.subject();
        let member_id = action.object.0;
        let removed = match self.db.process(DeleteTotp { member_id }).await {
            Ok(true) => self.record(TOTP_REMOVED, &action.caller, member_id).await,
            Ok(false) => Err(Error::NotFound),
            Err(error) => Err(error.into()),
        };
        logged(removed.map_err(TotpError::from))
    }
}

impl Processor<RegenerateRecoveryCodes> for TotpService {
    type Output = Vec<String>;
    type Error = TotpError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: RegenerateRecoveryCodes) -> Result<Vec<String>, TotpError> {
        logged(self.regenerate(input).await)
    }
}

impl Processor<FindSecondFactors> for TotpService {
    type Output = SecondFactors;
    type Error = TotpError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: FindSecondFactors) -> Result<SecondFactors, TotpError> {
        logged(self.find(input).await)
    }
}

impl Processor<CheckTotp> for TotpService {
    type Output = Reported;
    type Error = TotpError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: CheckTotp) -> Result<Reported, TotpError> {
        logged(self.check_totp(input).await)
    }
}

impl Processor<CheckRecoveryCode> for TotpService {
    type Output = Reported;
    type Error = TotpError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: CheckRecoveryCode) -> Result<Reported, TotpError> {
        logged(self.check_recovery_code(input).await)
    }
}
