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
//! Mailed codes (`email_code`, `magic_link`) need two more calls, both for
//! [`EmailCodeService`](crate::services::email_code::EmailCodeService):
//! [`PrepareEmailCode`] before a code is drawn, and [`TakeOverFlow`] when a
//! link opened in another browser moves the flow there. An upstream
//! provider's callback, which names a flow only by the hash its
//! authorization kept, begins its attempt with [`ResumeAttempt`].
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
//!
//! An enrolment is the same flow begun for an invited member, who has no
//! credential yet ([`StartEnrolment`], the member `RedeemInvitation`
//! returned). It offers nothing until the member has a username
//! ([`NameEnrolment`]); then only the methods that can be a first
//! credential ([`SignInMethod::enrols`]), and only a passkey when the
//! member will need a second factor. The method's service enrols the
//! credential, activates the member
//! ([`EnrolmentService`](crate::services::enrolment::EnrolmentService)) and
//! reports it, and the flow goes on as a sign-in.
//!
//! An administrator may instead give an invited member an enrolment link
//! ([`IssueEnrolmentLink`]): opening it ([`StartEnrolmentFromLink`]) begins
//! the same enrolment, once. The first administrator of a fresh deployment
//! gets one from the operator ([`IssueAdministratorEnrolmentLink`]).

use crate::config::{FailToBanConfig, PolicyConfig};
use crate::entities::redis::enrolment_link::{
    ENROLMENT_LINK_LIFETIME, ENROLMENT_LINKS, EnrolmentLink,
};
use crate::entities::redis::sign_in::{
    AttemptKey, FLOWS, FindLockout, FlowState, NoticeKey, PendingEnrolment, SetLockout,
    address_bucket, failure_bucket, identifier_hash, notice_throttle,
};
use crate::events::audit::{
    ENROLMENT_LINK_ISSUED, SIGN_IN_FAILED, SIGN_IN_LOCKED, SIGN_IN_REFUSED, SIGN_IN_SUCCEEDED,
    STEP_UP_SUCCEEDED,
};
use crate::events::sign_in::IdentifierLocked;
use crate::permissions::WriteEnrolmentLinks;
use crate::services::session::{
    CreateSession, CreatedSession, RefreshAuthentication, SessionService,
};
use crate::utils::method::{self, SignInMethod, second_factor_satisfied};
use crate::utils::return_target;
use crate::utils::time::{instant_unix_ms, utc};
use crate::utils::token::{self, ENROLMENT_LINK_PREFIX, FLOW_PREFIX, TokenHash};
use base::Error;
use base::config::{SiteMetadataConfig, WebOrigin};
use base::entities::redis::{RedisDb, address_name};
use base::events::audit::AuditRecord;
use base::rpc::resource_exhausted;
use base::services::config::{ConfigLoader, LoadConfig};
use itertools::Itertools;
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::entities::db::role::RoleId;
use membership::services::access::{Allowed, Guard, MemberObject};
use membership::services::bootstrap::Bootstrapped;
use membership::services::member::MemberState;
use membership::services::query::{
    FindMemberNames, FindRecipient, FindSignInMember, HoldsAnyRole, MembershipQueryService,
    RecipientState,
};
use membership::services::resolver::PermissionResolver;
use membership::utils::text::{ValidDisplayName, ValidUsername};
use rebac::{Caller, Subject};
use std::net::IpAddr;
use std::time::{Duration, SystemTime};
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::ReadWrite;
use wakuwaku::entity::redis::collection::token_bucket_limiter::Admission;
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::Proven;

/// The longest identifier accepted, in bytes: any email address fits.
const IDENTIFIER_MAX_LEN: usize = 320;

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
    /// A step-up stays in the browser of its session: a link opened in
    /// another one can't take it over.
    #[error("a step-up continues only in its own browser")]
    StepUpElsewhere,
    /// [`NameEnrolment`] after the enrolment's credential counted.
    #[error("the enrolment has its credential already")]
    Enrolled,
    /// No enrolment link has the token: it never existed, ran out, or was
    /// used.
    #[error("no such enrolment link")]
    LinkNotFound,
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
            SignInError::RateLimited { retry_after } => {
                resource_exhausted("too many attempts", retry_after)
            }
            SignInError::Locked { retry_after } => {
                resource_exhausted("too many failed attempts", Some(retry_after))
            }
            SignInError::Refused => tonic::Status::permission_denied("sign-in refused"),
            SignInError::StepUpElsewhere => {
                tonic::Status::failed_precondition("a step-up continues only in its own browser")
            }
            SignInError::Enrolled => tonic::Status::failed_precondition("the enrolment is done"),
            SignInError::LinkNotFound => tonic::Status::not_found("enrolment link not found"),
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
/// costs no verification and learns nothing. `ip` and `user_agent` are the
/// visitor's, as the web server saw them.
pub struct BeginAttempt {
    pub flow: String,
    pub method: SignInMethod,
    pub ip: IpAddr,
    pub user_agent: Option<String>,
}

/// [`BeginAttempt`] on the flow whose ID hashes to `flow`. Not exposed over
/// RPC: for a method whose check returns through a request that can't
/// carry the flow's ID (an upstream provider's callback), which kept its
/// hash instead.
pub struct ResumeAttempt {
    pub flow: TokenHash,
    pub method: SignInMethod,
    pub ip: IpAddr,
    pub user_agent: Option<String>,
}

/// Leave to check one credential. Only [`BeginAttempt`] (or
/// [`ResumeAttempt`]) makes one, so no result reaches a flow past the
/// limits.
#[derive(Debug)]
pub struct Attempt {
    flow: TokenHash,
    flow_id: Uuid,
    method: SignInMethod,
    member: Option<MemberId>,
    key: Option<AttemptKey>,
    ip: IpAddr,
    user_agent: Option<String>,
    step_up: bool,
    enrolment: Option<PendingEnrolment>,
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

    /// The hash of the flow's ID: what a method keys its own state of the
    /// flow by.
    pub const fn flow(&self) -> TokenHash {
        self.flow
    }

    /// What audit records name the flow by ([`FlowState::id`]).
    pub const fn flow_id(&self) -> Uuid {
        self.flow_id
    }

    /// The visitor's address.
    pub const fn ip(&self) -> IpAddr {
        self.ip
    }

    /// The visitor's user agent.
    pub fn user_agent(&self) -> Option<&str> {
        self.user_agent.as_deref()
    }

    /// The invited member the flow enrols, if it is an enrolment flow.
    pub const fn enrolment(&self) -> Option<&PendingEnrolment> {
        self.enrolment.as_ref()
    }
}

/// Ask to mail a code for `flow`. Not exposed over RPC: the email-code
/// service calls it before it draws a code. Refused like [`BeginAttempt`]
/// when the step offers neither `email_code` nor `magic_link`, or the
/// identifier is locked; `InvalidInput` for a flow begun without an
/// identifier, whose code could go to nobody.
pub struct PrepareEmailCode {
    pub flow: String,
}

/// Whom a flow's code goes to, and what it carries.
#[derive(Debug)]
pub struct EmailCodeTarget {
    /// The hash of the flow's ID.
    pub flow: TokenHash,
    /// `None` when the identifier names no active member: mail nothing,
    /// and answer the same.
    pub member: Option<MemberId>,
    /// What asking for codes is counted against: the identifier typed, or
    /// the member of a step-up.
    pub key: AttemptKey,
    /// The step offers `email_code`: mail a code.
    pub code: bool,
    /// The step offers `magic_link`: mail a link.
    pub link: bool,
    pub step_up: bool,
}

/// Move the flow whose ID hashes to `flow` to a new ID, for the browser a
/// mailed link was opened in, and begin an attempt with `method` in it.
/// The old ID stops working. Not exposed over RPC: only a link names a
/// flow by its hash. Refused like [`BeginAttempt`], and
/// [`SignInError::StepUpElsewhere`] for a step-up.
pub struct TakeOverFlow {
    pub flow: TokenHash,
    pub method: SignInMethod,
    pub ip: IpAddr,
    pub user_agent: Option<String>,
}

/// A flow under its new ID, and the attempt begun in it.
#[derive(Debug)]
pub struct TakenOver {
    /// The flow's new ID: a bearer secret, for the browser that took it.
    pub flow: String,
    pub attempt: Attempt,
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

/// Begin enrolling the first credential of the invited `member` (the one
/// `RedeemInvitation` returned). `NotFound` for an unknown member;
/// `InvalidInput` for one that isn't invited.
pub struct StartEnrolment {
    pub member: MemberId,
    pub return_to: Option<String>,
    pub ip: IpAddr,
}

/// The enrolment `flow` began with. `InvalidInput` for a flow that enrols
/// nobody.
pub struct FindEnrolment {
    pub flow: String,
}

/// Pick the names to activate the member with. `InvalidInput` when
/// `username` differs from the one the invitation fixed, when there is no
/// username at all, or for a flow that enrols nobody;
/// [`SignInError::Enrolled`] once a credential counted. A `None`
/// `display_name` clears an earlier pick.
pub struct NameEnrolment {
    pub flow: String,
    pub username: Option<Proven<String, ValidUsername>>,
    pub display_name: Option<Proven<String, ValidDisplayName>>,
}

/// An enrolment as its page shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnrolmentView {
    pub member: MemberId,
    /// The username the member gets: picked, else fixed by the invitation.
    pub username: Option<String>,
    /// The invitation fixed `username`; it can't change.
    pub username_fixed: bool,
    /// The display name the member gets, when known: picked, else the
    /// invitation's.
    pub display_name: Option<String>,
    pub step: Step,
}

impl EnrolmentView {
    fn new(enrolment: &PendingEnrolment, step: Step) -> Self {
        Self {
            member: MemberId(enrolment.member),
            username: enrolment.username().map(str::to_owned),
            username_fixed: enrolment.fixed_username.is_some(),
            display_name: enrolment.display_name().map(str::to_owned),
            step,
        }
    }
}

/// A flow that began an enrolment.
#[derive(Debug)]
pub struct StartedEnrolment {
    /// The flow's ID, as [`Started::flow`].
    pub flow: String,
    pub enrolment: EnrolmentView,
}

/// An enrolment link may be issued for the member.
pub type EnrolmentLinkGuard = Guard<MemberObject, Allowed<WriteEnrolmentLinks, MemberObject>>;

/// Issue the invited member the guard names a link to enrol its first
/// credential, returned only here. `NotFound` for an unknown member;
/// `InvalidInput` for one that isn't invited; `PermissionsDenied` when the
/// member holds root, secret, or an organization permission the caller
/// lacks, unless the caller holds root.
pub struct IssueEnrolmentLink {
    pub guard: EnrolmentLinkGuard,
}

/// An issued enrolment link.
#[derive(Debug)]
pub struct IssuedEnrolmentLink {
    /// `<web_origin>/enrol/link/<token>`.
    pub link: String,
    pub expires_at: PrimitiveDateTime,
}

/// [`IssueEnrolmentLink`] for the first administrator `manage-tool admin
/// create` just created. Unguarded: the [`Bootstrapped`] proof only comes
/// from `membership`'s `CreateAdministrator`, which the operator runs.
/// `InvalidInput` once the member isn't invited.
pub struct IssueAdministratorEnrolmentLink {
    pub member: Proven<MemberId, Bootstrapped>,
}

/// [`StartEnrolment`] for the member an enrolment link was issued for. The
/// link is used up; [`SignInError::LinkNotFound`] for an unknown, used or
/// expired one.
pub struct StartEnrolmentFromLink {
    pub link: String,
    pub return_to: Option<String>,
    pub ip: IpAddr,
}

/// The page an enrolment link opens.
pub fn enrolment_link(origin: &WebOrigin, token: &str) -> String {
    format!("{}/enrol/link/{token}", origin.as_str())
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

/// The methods an enrolment flow offers before its credential: the enabled
/// ones that enrol, and only multi-factor ones when the member will need a
/// second factor (`strict`). None while `named` is false.
pub(crate) fn enrolment_methods(
    enabled: &[SignInMethod],
    named: bool,
    strict: bool,
) -> Vec<SignInMethod> {
    if !named {
        return Vec::new();
    }
    enabled
        .iter()
        .copied()
        .filter(|method| method.enrols() && (!strict || method.multi_factor()))
        .unique()
        .collect()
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

    /// Whether `member` holds a role `policy` asks a second factor of.
    async fn holds_second_factor_role(
        &self,
        policy: &PolicyConfig,
        member: Uuid,
    ) -> Result<bool, Error> {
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
            .await
    }

    /// What `state`'s flow needs next under `policy`.
    async fn step(&self, policy: &PolicyConfig, state: &FlowState) -> Result<Step, Error> {
        let satisfied = satisfied(state);
        if let Some(enrolment) = &state.enrolment
            && satisfied.is_empty()
        {
            let strict = policy.require_second_factor
                || self
                    .holds_second_factor_role(policy, enrolment.member)
                    .await?;
            return Ok(Step::Primary(enrolment_methods(
                &policy.methods,
                enrolment.username().is_some(),
                strict,
            )));
        }
        // Asked only once a method has identified the member for sure, so
        // the roles of whoever an identifier names never show.
        let second_factor_required = match state.member_id {
            Some(_) if policy.require_second_factor => true,
            Some(member) if !satisfied.is_empty() => {
                self.holds_second_factor_role(policy, member).await?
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
    /// last one. `member` is who the flow had identified; `audit` adds the
    /// failure's flow and client to the record of a lockout.
    async fn failed(
        &self,
        key: Option<AttemptKey>,
        member: Option<Uuid>,
        ip: IpAddr,
        audit: impl FnOnce(AuditRecord) -> AuditRecord,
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
        let record =
            audit(AuditRecord::new(SIGN_IN_LOCKED)).detail("locked_until_unix_ms", locked_until);
        match member {
            Some(member) => record.subject(Subject::Member(member)),
            None => record,
        }
        .publish(&self.publisher)
        .await?;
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
            id: Uuid::now_v7(),
            identifier_hash: identifier.map(identifier_hash),
            member_id: member.map(|member| member.0),
            satisfied: Vec::new(),
            return_to,
            step_up_session: None,
            enrolment: None,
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
            id: Uuid::now_v7(),
            identifier_hash: None,
            member_id: Some(member),
            satisfied: Vec::new(),
            return_to,
            step_up_session: Some(input.caller.credential()),
            enrolment: None,
        })
        .await
    }

    async fn find_step(&self, input: FindStep) -> Result<Step, SignInError> {
        let state = self.flow(&token::hash(&input.flow)).await?;
        Ok(self.step(&self.policy().await?, &state).await?)
    }

    async fn start_enrolment(
        &self,
        input: StartEnrolment,
    ) -> Result<StartedEnrolment, SignInError> {
        let return_to = self.return_target(input.return_to).await?;
        self.admit(&self.limits().await?, input.ip).await?;
        self.enrol(input.member, return_to).await
    }

    /// Begin the enrolment of the invited `member`; `return_to` is checked.
    async fn enrol(
        &self,
        member: MemberId,
        return_to: Option<String>,
    ) -> Result<StartedEnrolment, SignInError> {
        let recipient = self
            .membership
            .process(FindRecipient {
                subject: Subject::Member(member.0),
            })
            .await?
            .ok_or(Error::NotFound)?;
        if recipient.state != RecipientState::Member(MemberState::Invited) {
            return Err(Error::InvalidInput.into());
        }
        let names = self
            .membership
            .process(FindMemberNames { member })
            .await?
            .ok_or(Error::NotFound)?;
        let enrolment = PendingEnrolment {
            member: member.0,
            fixed_username: names.username,
            invitation_display_name: names.display_name,
            username: None,
            display_name: None,
        };
        let view = |step| EnrolmentView::new(&enrolment, step);
        let started = self
            .begin(FlowState {
                id: Uuid::now_v7(),
                identifier_hash: None,
                member_id: None,
                satisfied: Vec::new(),
                return_to,
                step_up_session: None,
                enrolment: Some(enrolment.clone()),
            })
            .await?;
        Ok(StartedEnrolment {
            enrolment: view(started.step),
            flow: started.flow,
        })
    }

    async fn start_enrolment_from_link(
        &self,
        input: StartEnrolmentFromLink,
    ) -> Result<StartedEnrolment, SignInError> {
        let return_to = self.return_target(input.return_to).await?;
        self.admit(&self.limits().await?, input.ip).await?;
        let hash = token::hash(&input.link);
        let link = self
            .redis
            .process(ENROLMENT_LINKS.get(&hash))
            .await?
            .ok_or(SignInError::LinkNotFound)?;
        // Removing is the one-time gate: of two concurrent uses, one wins.
        if !self.redis.process(ENROLMENT_LINKS.remove(&hash)).await? {
            return Err(SignInError::LinkNotFound);
        }
        self.enrol(MemberId(link.member_id), return_to).await
    }

    async fn issue_enrolment_link(
        &self,
        input: IssueEnrolmentLink,
    ) -> Result<IssuedEnrolmentLink, Error> {
        let action = input.guard.subject();
        let member = action.object.0;
        self.ensure_invited(member).await?;
        // No escalation: the link's holder will act as the member.
        let now = SystemTime::now();
        let caller = self.resolver.authz(action.caller.subject(), now).await?;
        if !caller.root {
            let target = self.resolver.authz(Subject::Member(member.0), now).await?;
            if target.root
                || target.secret
                || target
                    .organization
                    .iter()
                    .any(|permission| !caller.organization.contains(permission))
            {
                return Err(Error::PermissionsDenied);
            }
        }
        self.put_enrolment_link(
            member,
            AuditRecord::new(ENROLMENT_LINK_ISSUED).caller(&action.caller),
        )
        .await
    }

    async fn issue_administrator_enrolment_link(
        &self,
        input: IssueAdministratorEnrolmentLink,
    ) -> Result<IssuedEnrolmentLink, Error> {
        let member = *input.member.subject();
        self.ensure_invited(member).await?;
        // No actor: the operator issued it.
        self.put_enrolment_link(member, AuditRecord::new(ENROLMENT_LINK_ISSUED))
            .await
    }

    /// `NotFound` for an unknown member, `InvalidInput` unless it is
    /// invited.
    async fn ensure_invited(&self, member: MemberId) -> Result<(), Error> {
        let recipient = self
            .membership
            .process(FindRecipient {
                subject: Subject::Member(member.0),
            })
            .await?
            .ok_or(Error::NotFound)?;
        if recipient.state == RecipientState::Member(MemberState::Invited) {
            Ok(())
        } else {
            Err(Error::InvalidInput)
        }
    }

    /// Store a new enrolment link for `member`, and publish `audit` about
    /// it.
    async fn put_enrolment_link(
        &self,
        member: MemberId,
        audit: AuditRecord,
    ) -> Result<IssuedEnrolmentLink, Error> {
        let site = self
            .config
            .process(LoadConfig::<SiteMetadataConfig>::new())
            .await?;
        let token = token::generate(ENROLMENT_LINK_PREFIX);
        let expires = SystemTime::now()
            .checked_add(ENROLMENT_LINK_LIFETIME)
            .ok_or_else(|| Error::Io(anyhow::anyhow!("time out of range")))?;
        let expires_at =
            utc(expires).ok_or_else(|| Error::Io(anyhow::anyhow!("time out of range")))?;
        self.redis
            .process(ENROLMENT_LINKS.put(
                &token::hash(&token),
                EnrolmentLink {
                    member_id: member.0,
                },
            ))
            .await?;
        audit
            .subject(Subject::Member(member.0))
            .detail("expires_at_unix_ms", instant_unix_ms(expires))
            .publish(&self.publisher)
            .await?;
        Ok(IssuedEnrolmentLink {
            link: enrolment_link(&site.web_origin, &token),
            expires_at,
        })
    }

    async fn find_enrolment(&self, input: FindEnrolment) -> Result<EnrolmentView, SignInError> {
        let state = self.flow(&token::hash(&input.flow)).await?;
        let Some(enrolment) = &state.enrolment else {
            return Err(Error::InvalidInput.into());
        };
        let step = self.step(&self.policy().await?, &state).await?;
        Ok(EnrolmentView::new(enrolment, step))
    }

    async fn name_enrolment(&self, input: NameEnrolment) -> Result<EnrolmentView, SignInError> {
        let flow = token::hash(&input.flow);
        let mut state = self.flow(&flow).await?;
        let Some(enrolment) = state.enrolment.as_mut() else {
            return Err(Error::InvalidInput.into());
        };
        if !state.satisfied.is_empty() {
            return Err(SignInError::Enrolled);
        }
        let picked = input.username.map(|name| name.subject().clone());
        match (&enrolment.fixed_username, &picked) {
            (Some(fixed), Some(picked)) if fixed != picked => {
                return Err(Error::InvalidInput.into());
            }
            (None, None) => return Err(Error::InvalidInput.into()),
            _ => {}
        }
        enrolment.username = picked;
        enrolment.display_name = input.display_name.map(|name| name.subject().clone());
        let view = EnrolmentView::new(enrolment, Step::Complete);
        let step = self.step(&self.policy().await?, &state).await?;
        self.redis.process(FLOWS.put(&flow, state)).await?;
        Ok(EnrolmentView { step, ..view })
    }

    /// Refuse every attempt on `key` while it is locked.
    async fn check_lockout(
        &self,
        limits: &FailToBanConfig,
        key: Option<AttemptKey>,
    ) -> Result<(), SignInError> {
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
        Ok(())
    }

    /// Begin an attempt with `method` on the flow `state`, stored as `flow`.
    async fn attempt(
        &self,
        flow: TokenHash,
        state: &FlowState,
        method: SignInMethod,
        ip: IpAddr,
        user_agent: Option<String>,
    ) -> Result<Attempt, SignInError> {
        let step = self.step(&self.policy().await?, state).await?;
        if !step.methods().contains(&method) {
            return Err(SignInError::MethodNotOffered);
        }
        let limits = self.limits().await?;
        self.admit(&limits, ip).await?;
        let key = attempt_key(state);
        self.check_lockout(&limits, key).await?;
        Ok(Attempt {
            flow,
            flow_id: state.id,
            method,
            member: state.member_id.map(MemberId),
            key,
            ip,
            user_agent,
            step_up: state.step_up_session.is_some(),
            enrolment: state.enrolment.clone(),
        })
    }

    async fn begin_attempt(&self, input: BeginAttempt) -> Result<Attempt, SignInError> {
        let flow = token::hash(&input.flow);
        let state = self.flow(&flow).await?;
        self.attempt(flow, &state, input.method, input.ip, input.user_agent)
            .await
    }

    async fn resume_attempt(&self, input: ResumeAttempt) -> Result<Attempt, SignInError> {
        let state = self.flow(&input.flow).await?;
        self.attempt(input.flow, &state, input.method, input.ip, input.user_agent)
            .await
    }

    async fn prepare_email_code(
        &self,
        input: PrepareEmailCode,
    ) -> Result<EmailCodeTarget, SignInError> {
        let flow = token::hash(&input.flow);
        let state = self.flow(&flow).await?;
        let step = self.step(&self.policy().await?, &state).await?;
        let code = step.methods().contains(&SignInMethod::EmailCode);
        let link = step.methods().contains(&SignInMethod::MagicLink);
        if !code && !link {
            return Err(SignInError::MethodNotOffered);
        }
        let key = attempt_key(&state).ok_or(SignInError::Internal(Error::InvalidInput))?;
        self.check_lockout(&self.limits().await?, Some(key)).await?;
        Ok(EmailCodeTarget {
            flow,
            member: state.member_id.map(MemberId),
            key,
            code,
            link,
            step_up: state.step_up_session.is_some(),
        })
    }

    async fn take_over(&self, input: TakeOverFlow) -> Result<TakenOver, SignInError> {
        let state = self.flow(&input.flow).await?;
        if state.step_up_session.is_some() {
            return Err(SignInError::StepUpElsewhere);
        }
        let mut attempt = self
            .attempt(input.flow, &state, input.method, input.ip, input.user_agent)
            .await?;
        let flow = token::generate(FLOW_PREFIX);
        let moved = token::hash(&flow);
        self.redis.process(FLOWS.put(&moved, state)).await?;
        // Of two browsers taking one flow, only the one that removes the
        // old ID keeps it.
        if !self.redis.process(FLOWS.remove(&input.flow)).await? {
            self.redis.process(FLOWS.remove(&moved)).await?;
            return Err(SignInError::FlowNotFound);
        }
        attempt.flow = moved;
        Ok(TakenOver { flow, attempt })
    }

    async fn report_factor(&self, input: ReportFactor) -> Result<Reported, SignInError> {
        let Attempt {
            flow,
            flow_id,
            method,
            member,
            key,
            ip,
            user_agent,
            step_up,
            enrolment: _,
        } = input.attempt;
        let context = |record: AuditRecord| record.flow(flow_id).client(ip, user_agent.as_deref());
        let rejected = |reason: &'static str, member: Option<Uuid>| {
            let record = context(AuditRecord::new(SIGN_IN_FAILED))
                .detail("method", method::name(method.auth_method()))
                .detail("reason", reason)
                .detail("step_up", step_up);
            match member {
                Some(member) => record.subject(Subject::Member(member)),
                None => record,
            }
        };
        let Outcome::Verified(verified) = input.outcome else {
            let member = member.map(|member| member.0);
            rejected("wrong_credential", member)
                .publish(&self.publisher)
                .await?;
            self.failed(key, member, ip, context).await?;
            return Ok(Reported::Rejected);
        };
        let mut state = self.flow(&flow).await?;
        if state
            .member_id
            .is_some_and(|expected| expected != verified.0)
        {
            rejected("other_member", state.member_id)
                .publish(&self.publisher)
                .await?;
            self.failed(key, state.member_id, ip, context).await?;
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
        let record = |action| {
            AuditRecord::new(action)
                .subject(Subject::Member(member))
                .flow(state.id)
                .client(input.ip, input.user_agent.as_deref())
                .detail("methods", state.satisfied.clone())
        };
        let authz = self
            .resolver
            .authz(Subject::Member(member), SystemTime::now())
            .await?;
        if !authz.active || (authz.root && !policy.permit_root_sign_in) {
            record(SIGN_IN_REFUSED)
                .detail("step_up", state.step_up_session.is_some())
                .publish(&self.publisher)
                .await?;
            return Err(SignInError::Refused);
        }
        // Single use: of two concurrent calls, only the one that removes
        // the flow signs in.
        if !self.redis.process(FLOWS.remove(&flow)).await? {
            return Err(SignInError::FlowNotFound);
        }
        let methods = satisfied(&state)
            .into_iter()
            .map(SignInMethod::auth_method)
            .collect();
        let (session, audit) = match state.step_up_session {
            Some(session) => {
                self.sessions
                    .process(RefreshAuthentication {
                        session,
                        member: MemberId(member),
                        methods,
                    })
                    .await?;
                (
                    None,
                    record(STEP_UP_SUCCEEDED).actor(Subject::Member(member), Some(session)),
                )
            }
            None => {
                let created = self
                    .sessions
                    .process(CreateSession {
                        member: MemberId(member),
                        methods,
                        ip: Some(input.ip),
                        user_agent: input.user_agent.clone(),
                    })
                    .await?;
                let audit = record(SIGN_IN_SUCCEEDED)
                    .actor(Subject::Member(member), Some(created.session.id))
                    .detail("enrolment", state.enrolment.is_some());
                (Some(created), audit)
            }
        };
        // The member is signed in already, so a failure here is only
        // logged.
        if let Err(error) = audit.publish(&self.publisher).await {
            tracing::error!(%error, "could not record a completed sign-in");
        }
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

impl Processor<ResumeAttempt> for SignInService {
    type Output = Attempt;
    type Error = SignInError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: ResumeAttempt) -> Result<Attempt, SignInError> {
        logged(self.resume_attempt(input).await)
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

impl Processor<PrepareEmailCode> for SignInService {
    type Output = EmailCodeTarget;
    type Error = SignInError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: PrepareEmailCode) -> Result<EmailCodeTarget, SignInError> {
        logged(self.prepare_email_code(input).await)
    }
}

impl Processor<TakeOverFlow> for SignInService {
    type Output = TakenOver;
    type Error = SignInError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: TakeOverFlow) -> Result<TakenOver, SignInError> {
        logged(self.take_over(input).await)
    }
}

impl Processor<StartEnrolment> for SignInService {
    type Output = StartedEnrolment;
    type Error = SignInError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: StartEnrolment) -> Result<StartedEnrolment, SignInError> {
        logged(self.start_enrolment(input).await)
    }
}

impl Processor<StartEnrolmentFromLink> for SignInService {
    type Output = StartedEnrolment;
    type Error = SignInError;

    #[tracing::instrument(skip_all)]
    async fn process(
        &self,
        input: StartEnrolmentFromLink,
    ) -> Result<StartedEnrolment, SignInError> {
        logged(self.start_enrolment_from_link(input).await)
    }
}

impl Processor<IssueEnrolmentLink> for SignInService {
    type Output = IssuedEnrolmentLink;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: IssueEnrolmentLink) -> Result<IssuedEnrolmentLink, Error> {
        self.issue_enrolment_link(input).await
    }
}

impl Processor<IssueAdministratorEnrolmentLink> for SignInService {
    type Output = IssuedEnrolmentLink;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(
        &self,
        input: IssueAdministratorEnrolmentLink,
    ) -> Result<IssuedEnrolmentLink, Error> {
        self.issue_administrator_enrolment_link(input).await
    }
}

impl Processor<FindEnrolment> for SignInService {
    type Output = EnrolmentView;
    type Error = SignInError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: FindEnrolment) -> Result<EnrolmentView, SignInError> {
        logged(self.find_enrolment(input).await)
    }
}

impl Processor<NameEnrolment> for SignInService {
    type Output = EnrolmentView;
    type Error = SignInError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: NameEnrolment) -> Result<EnrolmentView, SignInError> {
        logged(self.name_enrolment(input).await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SignInMethod::{EmailCode, Passkey, Password, RecoveryCode, Totp, Upstream};

    const ENABLED: [SignInMethod; 5] = [Passkey, Password, Totp, RecoveryCode, EmailCode];

    #[test]
    fn enrolment_links_are_pages_of_the_web_origin() {
        let origin = WebOrigin::try_from("https://id.example.com".to_owned()).unwrap();
        assert_eq!(
            enrolment_link(&origin, "enl_abc"),
            "https://id.example.com/enrol/link/enl_abc"
        );
    }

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

    #[test]
    fn an_enrolment_offers_only_methods_that_enrol() {
        assert_eq!(
            enrolment_methods(&[Passkey, Password, EmailCode, Upstream, Totp], true, false),
            vec![Passkey, Password, Upstream]
        );
    }

    #[test]
    fn an_unnamed_enrolment_offers_nothing() {
        assert_eq!(
            enrolment_methods(&[Passkey, Password, Upstream], false, false),
            Vec::new()
        );
    }

    #[test]
    fn a_strict_enrolment_offers_only_a_passkey() {
        assert_eq!(
            enrolment_methods(&[Passkey, Password, Upstream], true, true),
            vec![Passkey]
        );
        assert_eq!(
            enrolment_methods(&[Password, Upstream], true, true),
            Vec::new()
        );
    }
}
