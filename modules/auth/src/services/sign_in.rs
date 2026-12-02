//! `SignInService`: the sign-in flow.
//!
//! The web server can't skip a step, because it holds no rule: a flow lives
//! in Redis under an ID the browser keeps, each method's own service checks
//! its credential and reports the result here, and only [`CompleteSignIn`]
//! creates the session, once `@auth/policy` is satisfied.
//!
//! ```text
//! StartSignIn / StartStepUp ─► flow ID + Step
//!   per credential, in the method's service (password, passkey, …):
//!     BeginAttempt ─► Attempt      refused when the method isn't offered at
//!                                  this step, the address is out of
//!                                  attempts, or the identifier is locked
//!     check the credential of `attempt.member()`
//!     ReportFactor ─► Accepted(next Step) | Rejected
//! CompleteSignIn ─► the session (or the step-up's session, refreshed)
//! ```
//!
//! A [`Step`] is what the pages render next: the methods that can begin the
//! sign-in, then, when [`PolicyConfig`] asks for it, the methods that add a
//! second factor.
//!
//! **Nothing here tells a visitor whether an identifier exists.** A flow
//! begins the same way and offers the same methods whatever was typed, and
//! an identifier that names nobody is counted and locked like any other. A
//! method keeps that promise by checking a credential for
//! [`Attempt::member`] `None` too, as slowly as for a member, and reporting
//! [`Outcome::Failed`].
//!
//! Attempts are limited by `@auth/fail_to_ban` ([`FailToBanConfig`]).
//! Locking an identifier of a member publishes [`IdentifierLocked`].
//!
//! A step-up is the same flow begun by a signed-in member: completing it
//! moves the session's `authenticated_at` forward instead of creating a
//! session, which satisfies `rebac::AuthenticatedWithin`.

use crate::config::{FailToBanConfig, PolicyConfig};
use crate::entities::redis::sign_in::{
    AttemptKey, FLOWS, FindLockout, FlowState, NoticeKey, SetLockout, address_bucket, address_name,
    failure_bucket, identifier_hash, notice_throttle,
};
use crate::events::sign_in::IdentifierLocked;
use crate::services::session::{
    CreateSession, CreatedSession, RefreshAuthentication, SessionService,
};
use crate::utils::method::{self, SignInMethod, second_factor_satisfied};
use crate::utils::return_target;
use crate::utils::time::instant_unix_ms;
use crate::utils::token::{self, FLOW_PREFIX, TokenHash};
use base::Error;
use base::config::SiteMetadataConfig;
use base::entities::redis::RedisDb;
use base::services::config::{ConfigLoader, LoadConfig};
use itertools::Itertools;
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::entities::db::role::RoleId;
use membership::services::query::{FindSignInMember, HoldsAnyRole, MembershipQueryService};
use membership::services::resolver::PermissionResolver;
use rebac::{Caller, Subject};
use std::net::IpAddr;
use std::time::{Duration, SystemTime};
use tonic::metadata::MetadataValue;
use uuid::Uuid;
use wakuwaku::entity::ReadWrite;
use wakuwaku::entity::redis::collection::token_bucket_limiter::Admission;
use wakuwaku::iggy::Publisher;

/// The longest identifier accepted, in bytes: any email address fits.
const IDENTIFIER_MAX_LEN: usize = 320;

/// Metadata key of the whole seconds to wait before trying again, on the
/// `RESOURCE_EXHAUSTED` status of [`SignInError::RateLimited`] and
/// [`SignInError::Locked`].
pub const RETRY_AFTER_METADATA: &str = "retry-after";

/// Runs sign-in and step-up flows.
#[derive(Clone)]
pub struct SignInService {
    redis: RedisDb<ReadWrite>,
    publisher: Publisher,
    config: ConfigLoader,
    sessions: SessionService,
    membership: MembershipQueryService,
    resolver: PermissionResolver,
}

impl SignInService {
    pub const fn new(
        redis: RedisDb<ReadWrite>,
        publisher: Publisher,
        config: ConfigLoader,
        sessions: SessionService,
        membership: MembershipQueryService,
        resolver: PermissionResolver,
    ) -> Self {
        Self {
            redis,
            publisher,
            config,
            sessions,
            membership,
            resolver,
        }
    }
}

/// What a flow needs next. The methods are the enabled ones, in the order
/// of [`PolicyConfig::methods`], whoever is signing in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// One of these methods begins the sign-in.
    Primary(Vec<SignInMethod>),
    /// One of these methods adds the second factor the policy asks for.
    SecondFactor(Vec<SignInMethod>),
    /// The policy is satisfied: [`CompleteSignIn`] signs the member in.
    Complete,
}

impl Step {
    /// The methods that may be attempted now.
    pub fn methods(&self) -> &[SignInMethod] {
        match self {
            Self::Primary(methods) | Self::SecondFactor(methods) => methods,
            Self::Complete => &[],
        }
    }
}

/// Why a flow operation was refused.
#[derive(Debug, thiserror::Error)]
pub enum SignInError {
    /// No flow has the ID: it never existed, ran out, or was completed.
    #[error("no such sign-in flow")]
    FlowNotFound,
    #[error("the return target is not a page of the web frontend")]
    InvalidReturnTarget,
    /// The method is disabled, already counted, or not what this step
    /// takes.
    #[error("the method is not offered at this step")]
    MethodNotOffered,
    /// [`CompleteSignIn`] before the step is [`Step::Complete`].
    #[error("the sign-in policy is not satisfied yet")]
    Incomplete,
    /// The client address is out of attempts. `retry_after` is `None` when
    /// waiting won't help (`ip_max_attempts` is `0`).
    #[error("too many attempts from this address")]
    RateLimited { retry_after: Option<Duration> },
    /// The identifier is locked after repeated failures.
    #[error("too many failed attempts on this identifier")]
    Locked { retry_after: Duration },
    /// The member authenticated but may not sign in: no longer active, or a
    /// root holder while `@auth/policy` forbids root sign-in.
    #[error("the member may not sign in")]
    Refused,
    #[error(transparent)]
    Internal(#[from] Error),
}

impl From<redis::RedisError> for SignInError {
    fn from(error: redis::RedisError) -> Self {
        Self::Internal(error.into())
    }
}

impl From<wakuwaku::iggy::error::Error> for SignInError {
    fn from(error: wakuwaku::iggy::error::Error) -> Self {
        Self::Internal(error.into())
    }
}

/// `RESOURCE_EXHAUSTED`, with [`RETRY_AFTER_METADATA`] when waiting helps.
fn limited(message: &'static str, retry_after: Option<Duration>) -> tonic::Status {
    let mut status = tonic::Status::resource_exhausted(message);
    if let Some(wait) = retry_after {
        // Rounded up: a retry a moment early would be refused again.
        let secs = wait
            .as_secs()
            .saturating_add(u64::from(wait.subsec_nanos() > 0));
        status
            .metadata_mut()
            .insert(RETRY_AFTER_METADATA, MetadataValue::from(secs));
    }
    status
}

impl From<SignInError> for tonic::Status {
    fn from(error: SignInError) -> Self {
        match error {
            SignInError::FlowNotFound => tonic::Status::not_found("sign-in flow not found"),
            SignInError::InvalidReturnTarget => {
                tonic::Status::invalid_argument("invalid return target")
            }
            SignInError::MethodNotOffered => {
                tonic::Status::failed_precondition("method not offered at this step")
            }
            SignInError::Incomplete => tonic::Status::failed_precondition("sign-in not complete"),
            SignInError::RateLimited { retry_after } => limited("too many attempts", retry_after),
            SignInError::Locked { retry_after } => {
                limited("too many failed attempts", Some(retry_after))
            }
            SignInError::Refused => tonic::Status::permission_denied("sign-in refused"),
            SignInError::Internal(error) => error.into(),
        }
    }
}

/// Begin signing a visitor in.
///
/// `identifier` is the username or contact address the visitor typed;
/// `None` begins a flow for a method that identifies the member itself (a
/// passkey, an upstream provider). `return_to` must be a page of the web
/// frontend ([`return_target`]). `ip` is the visitor's address, as the web
/// server saw it.
pub struct StartSignIn {
    pub identifier: Option<String>,
    pub return_to: Option<String>,
    pub ip: IpAddr,
}

/// Begin a step-up: the signed-in member `caller` proves who they are
/// again, for the session the call was made with. `InvalidInput` for a
/// service account.
pub struct StartStepUp {
    pub caller: Caller,
    pub return_to: Option<String>,
    pub ip: IpAddr,
}

/// A flow that began.
#[derive(Debug)]
pub struct Started {
    /// The flow's ID: a bearer secret the browser keeps for every later
    /// call. Shown only here.
    pub flow: String,
    pub step: Step,
}

/// What the flow needs next.
pub struct FindStep {
    pub flow: String,
}

/// Ask to check one credential with `method`. Not exposed over RPC: a
/// method's service calls it before it checks, so that a refused attempt
/// costs no verification and learns nothing.
pub struct BeginAttempt {
    pub flow: String,
    pub method: SignInMethod,
    pub ip: IpAddr,
}

/// Leave to check one credential. Only [`BeginAttempt`] makes one, so no
/// result reaches a flow past the limits.
#[derive(Debug)]
pub struct Attempt {
    flow: TokenHash,
    method: SignInMethod,
    member: Option<MemberId>,
    key: Option<AttemptKey>,
    ip: IpAddr,
}

impl Attempt {
    /// The member whose credential to check. `None` when the flow has
    /// identified nobody: the identifier names no active member (check a
    /// dummy credential, then report [`Outcome::Failed`]), or the method is
    /// to identify the member itself.
    pub const fn member(&self) -> Option<MemberId> {
        self.member
    }

    pub const fn method(&self) -> SignInMethod {
        self.method
    }
}

/// What checking a credential found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The credential is this member's.
    Verified(MemberId),
    Failed,
}

/// Report the outcome of an [`Attempt`]. Not exposed over RPC: only the
/// service that checked the credential knows it.
pub struct ReportFactor {
    pub attempt: Attempt,
    pub outcome: Outcome,
}

/// What a report did to its flow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reported {
    /// The method counts; this is what the flow needs next.
    Accepted(Step),
    /// The credential was wrong, or belongs to another member than the
    /// flow's. The flow is unchanged, and the failure counted.
    Rejected,
}

/// Finish a flow whose step is [`Step::Complete`]. The flow is used up.
pub struct CompleteSignIn {
    pub flow: String,
    pub ip: IpAddr,
    /// Kept with the session, up to its first 512 characters.
    pub user_agent: Option<String>,
}

/// A finished flow.
pub struct Completed {
    /// The new session and its token; `None` for a step-up, whose session
    /// stays as it is.
    pub session: Option<CreatedSession>,
    /// A path on the web origin.
    pub return_to: Option<String>,
}

/// What a flow needs next, given the `enabled` methods, the ones already
/// `satisfied`, and whether its member needs a second factor.
pub(crate) fn next_step(
    enabled: &[SignInMethod],
    satisfied: &[SignInMethod],
    second_factor_required: bool,
) -> Step {
    let offered = |wanted: fn(SignInMethod) -> bool| {
        enabled
            .iter()
            .copied()
            .filter(|method| wanted(*method) && !satisfied.contains(method))
            .unique()
            .collect()
    };
    if satisfied.iter().all(|method| method.second_factor_only()) {
        Step::Primary(offered(|method| !method.second_factor_only()))
    } else if second_factor_required && !second_factor_satisfied(satisfied) {
        Step::SecondFactor(offered(|method| {
            method.second_factor_only() || method.multi_factor()
        }))
    } else {
        Step::Complete
    }
}

/// The methods `state` counts.
fn satisfied(state: &FlowState) -> Vec<SignInMethod> {
    state
        .satisfied
        .iter()
        .filter_map(|name| method::from_name(name).and_then(SignInMethod::from_auth_method))
        .collect()
}

/// What failures of `state`'s flow are counted against: the identifier
/// typed, else the member a method identified.
fn attempt_key(state: &FlowState) -> Option<AttemptKey> {
    state
        .identifier_hash
        .map(AttemptKey::Identifier)
        .or(state.member_id.map(AttemptKey::Member))
}

/// Logs a refusal at `debug` and a failure at `error`: refusals are
/// expected, and frequent under attack.
fn logged<T>(result: Result<T, SignInError>) -> Result<T, SignInError> {
    match &result {
        Err(SignInError::Internal(error)) => {
            tracing::error!(%error, "a sign-in flow operation failed");
        }
        Err(refusal) => tracing::debug!(%refusal, "refused a sign-in flow operation"),
        Ok(_) => {}
    }
    result
}

impl SignInService {
    async fn policy(&self) -> Result<PolicyConfig, Error> {
        self.config.process(LoadConfig::<PolicyConfig>::new()).await
    }

    async fn limits(&self) -> Result<FailToBanConfig, Error> {
        self.config
            .process(LoadConfig::<FailToBanConfig>::new())
            .await
    }

    async fn flow(&self, flow: &TokenHash) -> Result<FlowState, SignInError> {
        self.redis
            .process(FLOWS.get(flow))
            .await?
            .ok_or(SignInError::FlowNotFound)
    }

    /// What `state`'s flow needs next under `policy`.
    async fn step(&self, policy: &PolicyConfig, state: &FlowState) -> Result<Step, Error> {
        let satisfied = satisfied(state);
        // Asked only once a method has identified the member for sure, so
        // the roles of whoever an identifier names never show.
        let second_factor_required = match state.member_id {
            Some(_) if policy.require_second_factor => true,
            Some(member) if !satisfied.is_empty() => {
                self.membership
                    .process(HoldsAnyRole {
                        subject: Subject::Member(member),
                        roles: policy
                            .second_factor_roles
                            .iter()
                            .copied()
                            .map(RoleId)
                            .collect(),
                        now: SystemTime::now(),
                    })
                    .await?
            }
            _ => false,
        };
        Ok(next_step(
            &policy.methods,
            &satisfied,
            second_factor_required,
        ))
    }

    /// `target` as a path on the web origin.
    async fn return_target(&self, target: Option<String>) -> Result<Option<String>, SignInError> {
        let Some(target) = target else {
            return Ok(None);
        };
        let site = self
            .config
            .process(LoadConfig::<SiteMetadataConfig>::new())
            .await?;
        return_target::normalize(&site.web_origin, &target)
            .map(Some)
            .ok_or(SignInError::InvalidReturnTarget)
    }

    /// Take one attempt from the client address `ip`.
    async fn admit(&self, limits: &FailToBanConfig, ip: IpAddr) -> Result<(), SignInError> {
        if !limits.enabled {
            return Ok(());
        }
        let bucket = address_bucket(limits.ip_max_attempts, limits.ip_find_time_secs);
        match self
            .redis
            .process(bucket.acquire(address_name(ip).as_str(), 1))
            .await?
        {
            Admission::Allowed { .. } => Ok(()),
            Admission::Denied { retry_after } => Err(SignInError::RateLimited { retry_after }),
        }
    }

    /// Store `state` as a new flow.
    async fn begin(&self, state: FlowState) -> Result<Started, SignInError> {
        let policy = self.policy().await?;
        let step = self.step(&policy, &state).await?;
        let flow = token::generate(FLOW_PREFIX);
        self.redis
            .process(FLOWS.put(&token::hash(&flow), state))
            .await?;
        Ok(Started { flow, step })
    }

    /// Count a failed attempt against `key`, and lock it when that was its
    /// last one. `member` is who the flow had identified.
    async fn failed(
        &self,
        key: Option<AttemptKey>,
        member: Option<Uuid>,
        ip: IpAddr,
    ) -> Result<(), SignInError> {
        let limits = self.limits().await?;
        let Some(key) = key.filter(|_| limits.enabled) else {
            return Ok(());
        };
        let failures = failure_bucket(limits.max_failures, limits.find_time_secs);
        let admission = self.redis.process(failures.acquire(&key, 1)).await?;
        if matches!(admission, Admission::Allowed { remaining } if remaining > 0) {
            return Ok(());
        }
        let ban = Duration::from_secs(limits.ban_time_secs.max(1));
        let locked_at = instant_unix_ms(SystemTime::now());
        let locked_until =
            locked_at.saturating_add(i64::try_from(ban.as_millis()).unwrap_or(i64::MAX));
        let newly_locked = self
            .redis
            .process(SetLockout {
                key,
                until_unix_ms: locked_until,
                ttl: ban,
            })
            .await?;
        if !newly_locked {
            return Ok(());
        }
        tracing::warn!(%ip, ?member, "locked a sign-in identifier after repeated failures");
        let Some(member_id) = member else {
            return Ok(());
        };
        let notify_member = limits.notify_member
            && self
                .redis
                .process(
                    notice_throttle(limits.notify_interval_secs).try_lock(&NoticeKey(member_id)),
                )
                .await?
                .is_some();
        self.publisher
            .publish(IdentifierLocked {
                member_id,
                locked_at_unix_ms: locked_at,
                locked_until_unix_ms: locked_until,
                ip: ip.to_string(),
                notify_member,
            })
            .await?;
        Ok(())
    }

    async fn start_sign_in(&self, input: StartSignIn) -> Result<Started, SignInError> {
        let return_to = self.return_target(input.return_to).await?;
        let identifier = input
            .identifier
            .as_deref()
            .map(str::trim)
            .filter(|identifier| !identifier.is_empty());
        if identifier.is_some_and(|identifier| identifier.len() > IDENTIFIER_MAX_LEN) {
            return Err(Error::InvalidInput.into());
        }
        self.admit(&self.limits().await?, input.ip).await?;
        let member = match identifier {
            Some(identifier) => {
                self.membership
                    .process(FindSignInMember {
                        identifier: identifier.to_owned(),
                    })
                    .await?
            }
            None => None,
        };
        self.begin(FlowState {
            identifier_hash: identifier.map(identifier_hash),
            member_id: member.map(|member| member.0),
            satisfied: Vec::new(),
            return_to,
            step_up_session: None,
        })
        .await
    }

    async fn start_step_up(&self, input: StartStepUp) -> Result<Started, SignInError> {
        let Subject::Member(member) = input.caller.subject() else {
            return Err(Error::InvalidInput.into());
        };
        let return_to = self.return_target(input.return_to).await?;
        self.admit(&self.limits().await?, input.ip).await?;
        self.begin(FlowState {
            identifier_hash: None,
            member_id: Some(member),
            satisfied: Vec::new(),
            return_to,
            step_up_session: Some(input.caller.credential()),
        })
        .await
    }

    async fn find_step(&self, input: FindStep) -> Result<Step, SignInError> {
        let state = self.flow(&token::hash(&input.flow)).await?;
        Ok(self.step(&self.policy().await?, &state).await?)
    }

    async fn begin_attempt(&self, input: BeginAttempt) -> Result<Attempt, SignInError> {
        let flow = token::hash(&input.flow);
        let state = self.flow(&flow).await?;
        let step = self.step(&self.policy().await?, &state).await?;
        if !step.methods().contains(&input.method) {
            return Err(SignInError::MethodNotOffered);
        }
        let limits = self.limits().await?;
        self.admit(&limits, input.ip).await?;
        let key = attempt_key(&state);
        if let Some(key) = key.filter(|_| limits.enabled)
            && let Some(until) = self.redis.process(FindLockout { key }).await?
        {
            let left = until.saturating_sub(instant_unix_ms(SystemTime::now()));
            if let Ok(left @ 1..) = u64::try_from(left) {
                return Err(SignInError::Locked {
                    retry_after: Duration::from_millis(left),
                });
            }
        }
        Ok(Attempt {
            flow,
            method: input.method,
            member: state.member_id.map(MemberId),
            key,
            ip: input.ip,
        })
    }

    async fn report_factor(&self, input: ReportFactor) -> Result<Reported, SignInError> {
        let Attempt {
            flow,
            method,
            member,
            key,
            ip,
        } = input.attempt;
        let Outcome::Verified(verified) = input.outcome else {
            self.failed(key, member.map(|member| member.0), ip).await?;
            return Ok(Reported::Rejected);
        };
        let mut state = self.flow(&flow).await?;
        if state
            .member_id
            .is_some_and(|expected| expected != verified.0)
        {
            self.failed(key, state.member_id, ip).await?;
            return Ok(Reported::Rejected);
        }
        let name = method::name(method.auth_method());
        if !state.satisfied.iter().any(|counted| counted == name) {
            state.satisfied.push(name.to_owned());
        }
        state.member_id = Some(verified.0);
        let step = self.step(&self.policy().await?, &state).await?;
        self.redis.process(FLOWS.put(&flow, state)).await?;
        Ok(Reported::Accepted(step))
    }

    async fn complete(&self, input: CompleteSignIn) -> Result<Completed, SignInError> {
        let flow = token::hash(&input.flow);
        let state = self.flow(&flow).await?;
        let policy = self.policy().await?;
        let (Some(member), Step::Complete) = (state.member_id, self.step(&policy, &state).await?)
        else {
            return Err(SignInError::Incomplete);
        };
        let authz = self
            .resolver
            .authz(Subject::Member(member), SystemTime::now())
            .await?;
        if !authz.active || (authz.root && !policy.permit_root_sign_in) {
            return Err(SignInError::Refused);
        }
        // Single use: of two concurrent calls, only the one that removes
        // the flow signs in.
        if !self.redis.process(FLOWS.remove(&flow)).await? {
            return Err(SignInError::FlowNotFound);
        }
        let member = MemberId(member);
        let methods = satisfied(&state)
            .into_iter()
            .map(SignInMethod::auth_method)
            .collect();
        let session = match state.step_up_session {
            Some(session) => {
                self.sessions
                    .process(RefreshAuthentication {
                        session,
                        member,
                        methods,
                    })
                    .await?;
                None
            }
            None => Some(
                self.sessions
                    .process(CreateSession {
                        member,
                        methods,
                        ip: Some(input.ip),
                        user_agent: input.user_agent,
                    })
                    .await?,
            ),
        };
        self.forgive(attempt_key(&state)).await;
        Ok(Completed {
            session,
            return_to: state.return_to,
        })
    }

    /// Give `key` its failures back after a sign-in. The member is signed
    /// in already, so a failure here is only logged.
    async fn forgive(&self, key: Option<AttemptKey>) {
        let result = async {
            let limits = self.limits().await?;
            if let Some(key) = key.filter(|_| limits.enabled) {
                let failures = failure_bucket(limits.max_failures, limits.find_time_secs);
                self.redis.process(failures.reset(&key)).await?;
            }
            Ok::<(), Error>(())
        }
        .await;
        if let Err(error) = result {
            tracing::error!(%error, "could not reset the failures of a signed-in identifier");
        }
    }
}

impl Processor<StartSignIn> for SignInService {
    type Output = Started;
    type Error = SignInError;

    // No `err` here or below: `logged` reports refusals at `debug`.
    #[tracing::instrument(skip_all)]
    async fn process(&self, input: StartSignIn) -> Result<Started, SignInError> {
        logged(self.start_sign_in(input).await)
    }
}

impl Processor<StartStepUp> for SignInService {
    type Output = Started;
    type Error = SignInError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: StartStepUp) -> Result<Started, SignInError> {
        logged(self.start_step_up(input).await)
    }
}

impl Processor<FindStep> for SignInService {
    type Output = Step;
    type Error = SignInError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: FindStep) -> Result<Step, SignInError> {
        logged(self.find_step(input).await)
    }
}

impl Processor<BeginAttempt> for SignInService {
    type Output = Attempt;
    type Error = SignInError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: BeginAttempt) -> Result<Attempt, SignInError> {
        logged(self.begin_attempt(input).await)
    }
}

impl Processor<ReportFactor> for SignInService {
    type Output = Reported;
    type Error = SignInError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: ReportFactor) -> Result<Reported, SignInError> {
        logged(self.report_factor(input).await)
    }
}

impl Processor<CompleteSignIn> for SignInService {
    type Output = Completed;
    type Error = SignInError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: CompleteSignIn) -> Result<Completed, SignInError> {
        logged(self.complete(input).await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SignInMethod::{EmailCode, Passkey, Password, RecoveryCode, Totp, Upstream};

    const ENABLED: [SignInMethod; 5] = [Passkey, Password, Totp, RecoveryCode, EmailCode];

    #[test]
    fn a_flow_begins_with_a_method_that_can_stand_alone() {
        assert_eq!(
            next_step(&ENABLED, &[], false),
            Step::Primary(vec![Passkey, Password, EmailCode])
        );
        // The same whether or not a second factor will be asked for.
        assert_eq!(
            next_step(&ENABLED, &[], true),
            Step::Primary(vec![Passkey, Password, EmailCode])
        );
    }

    #[test]
    fn one_method_completes_a_flow_unless_a_second_factor_is_required() {
        assert_eq!(next_step(&ENABLED, &[Password], false), Step::Complete);
        assert_eq!(
            next_step(&ENABLED, &[Password], true),
            Step::SecondFactor(vec![Passkey, Totp, RecoveryCode])
        );
        assert_eq!(
            next_step(&ENABLED, &[EmailCode], true),
            Step::SecondFactor(vec![Passkey, Totp, RecoveryCode])
        );
    }

    #[test]
    fn a_passkey_or_a_code_on_top_satisfies_the_second_factor() {
        assert_eq!(next_step(&ENABLED, &[Passkey], true), Step::Complete);
        assert_eq!(next_step(&ENABLED, &[Password, Totp], true), Step::Complete);
        assert_eq!(
            next_step(&ENABLED, &[Password, RecoveryCode], true),
            Step::Complete
        );
    }

    #[test]
    fn only_enabled_methods_are_offered_in_the_configured_order() {
        let enabled = [Totp, Upstream, Password, Upstream];
        assert_eq!(
            next_step(&enabled, &[], false),
            Step::Primary(vec![Upstream, Password])
        );
        assert_eq!(
            next_step(&enabled, &[Upstream], true),
            Step::SecondFactor(vec![Totp])
        );
        // No second factor is enabled: the flow can't go on, and says so.
        assert_eq!(
            next_step(&[Password], &[Password], true),
            Step::SecondFactor(Vec::new())
        );
    }
}
