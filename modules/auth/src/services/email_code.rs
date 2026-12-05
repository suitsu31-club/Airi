//! `EmailCodeService`: codes mailed to a member, each with a link that
//! does the same, to sign in or to verify a contact address.
//!
//! **Signing in.** In a flow whose step offers `email_code` or
//! `magic_link`, the visitor asks for a code ([`RequestSignInCode`]): it goes
//! to the notification addresses of the member the identifier names, which
//! are verified, and replaces the flow's earlier code. The answer is the
//! same, and as fast, when the identifier names nobody: a code is drawn and
//! stored all the same, and the event that mails it is published without
//! waiting. Typing the code checks it in the flow ([`CheckEmailCode`]:
//! [`BeginAttempt`], check, [`ReportFactor`]). Email counts as one factor
//! only, so a flow that needs a second factor still asks for one. A
//! forgotten password is reset this way: signing in with a code satisfies
//! the step-up that setting a password needs.
//!
//! **The link.** Opened in the browser that holds the flow
//! ([`OpenSignInLink`] with the flow's ID), it counts like the code. Opened
//! anywhere else, it uses nothing and asks to confirm
//! ([`LinkOpened::ConfirmationRequired`]): a mail scanner fetching the link
//! signs nobody in, and someone sent a link for an account that isn't
//! theirs sees whose it is. Confirming ([`ConfirmSignInLink`]) moves the
//! flow to this browser under a new ID; the first browser's ID stops
//! working. A step-up never moves: its link works only in the browser of
//! its session.
//!
//! **Contact addresses.** A signed-in member asks to verify one of its
//! unverified addresses ([`RequestContactVerification`]); the code and a
//! link go to that address. Either, used by the same member, marks it
//! verified in `membership`.
//!
//! A code is six digits, stored only as a hash ([`email_code`]); a link
//! holds a bearer token, stored only as its hash. Using either uses up
//! both. A code takes `@auth/email_code` `max_attempts` tries, counted
//! before it is compared; the try past them uses it up. Asking is limited
//! per identifier (or address) and, for a sign-in, per client address
//! ([`EmailCodeConfig`]).

use crate::config::EmailCodeConfig;
use crate::entities::redis::email_code::{
    CONTACT_CODE_LIFETIME, CONTACT_CODES, CONTACT_LINKS, ContactKey, ContactLink, CountTry,
    PendingContactCode, PendingSignInCode, SIGN_IN_CODE_LIFETIME, SIGN_IN_CODES, SIGN_IN_LINKS,
    SignInLink, address_bucket, request_bucket,
};
use crate::entities::redis::sign_in::{AttemptKey, identifier_hash};
use crate::events::audit::CONTACT_ADDRESS_VERIFIED;
use crate::events::email_code::{EmailCodeIssued, EmailCodePurpose};
use crate::services::OwnGuard;
use crate::services::sign_in::{
    BeginAttempt, EmailCodeTarget, Outcome, PrepareEmailCode, ReportFactor, Reported, SignInError,
    SignInService, TakeOverFlow, TakenOver,
};
use crate::utils::email_code;
use crate::utils::method::SignInMethod;
use crate::utils::time::{instant_unix_ms, utc};
use crate::utils::token::{self, MAGIC_LINK_PREFIX, TokenHash};
use anyhow::anyhow;
use base::Error;
use base::config::SiteMetadataConfig;
use base::entities::redis::{RedisDb, address_name};
use base::events::audit::AuditRecord;
use base::rpc::resource_exhausted;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::services::member::{ContactAddressId, MarkContactAddressVerified, MemberService};
use membership::services::query::{FindContactAddress, FindMemberNames, MembershipQueryService};
use rebac::{Caller, Subject};
use std::net::IpAddr;
use std::time::{Duration, SystemTime};
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::ReadWrite;
use wakuwaku::entity::redis::collection::token_bucket_limiter::{Admission, TokenBucket};
use wakuwaku::iggy::Publisher;

/// The most bytes of a typed code checked; a code with spaces fits.
const MAX_TYPED_CODE: usize = 64;

/// Mails codes and links, and checks them.
#[derive(Clone)]
pub struct EmailCodeService {
    redis: RedisDb<ReadWrite>,
    publisher: Publisher,
    config: ConfigLoader,
    sign_in: SignInService,
    membership: MembershipQueryService,
    members: MemberService,
}

impl EmailCodeService {
    pub const fn new(
        redis: RedisDb<ReadWrite>,
        publisher: Publisher,
        config: ConfigLoader,
        sign_in: SignInService,
        membership: MembershipQueryService,
        members: MemberService,
    ) -> Self {
        Self {
            redis,
            publisher,
            config,
            sign_in,
            membership,
            members,
        }
    }
}

/// Why an email-code operation was refused.
#[derive(Debug, thiserror::Error)]
pub enum EmailCodeError {
    /// Too many codes asked for the identifier, the contact address or from
    /// the client address. `retry_after` is `None` when waiting won't help.
    #[error("too many codes asked for")]
    RateLimited { retry_after: Option<Duration> },
    /// No link has the token: it never existed, ran out, was used, or a
    /// newer code replaced it.
    #[error("no such link")]
    LinkNotFound,
    /// A contact-address code is wrong, ran out, was used up, or none was
    /// asked for.
    #[error("wrong code")]
    WrongCode,
    #[error(transparent)]
    SignIn(#[from] SignInError),
    #[error(transparent)]
    Internal(#[from] Error),
}

impl From<redis::RedisError> for EmailCodeError {
    fn from(error: redis::RedisError) -> Self {
        Self::Internal(error.into())
    }
}

impl From<EmailCodeError> for tonic::Status {
    fn from(error: EmailCodeError) -> Self {
        match error {
            EmailCodeError::RateLimited { retry_after } => {
                resource_exhausted("too many codes asked for", retry_after)
            }
            EmailCodeError::LinkNotFound => tonic::Status::not_found("link expired or used"),
            EmailCodeError::WrongCode => tonic::Status::invalid_argument("wrong or expired code"),
            EmailCodeError::SignIn(error) => error.into(),
            EmailCodeError::Internal(error) => error.into(),
        }
    }
}

/// Mail a code for `flow` to the member its identifier names. Answers when
/// the code stops working, whether or not anyone receives it. `ip` is the
/// visitor's address, as the web server saw it.
pub struct RequestSignInCode {
    pub flow: String,
    pub ip: IpAddr,
}

/// Check the mailed `code` against `flow`, and report it to the flow.
pub struct CheckEmailCode {
    pub flow: String,
    pub code: String,
    pub ip: IpAddr,
    /// The visitor's user agent, as the web server saw it.
    pub user_agent: Option<String>,
}

/// Open a mailed sign-in link. `flow` is the flow the browser holds, if
/// any.
pub struct OpenSignInLink {
    pub link: String,
    pub flow: Option<String>,
    pub ip: IpAddr,
    /// The visitor's user agent, as the web server saw it.
    pub user_agent: Option<String>,
}

/// What opening a link did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkOpened {
    /// The browser holds the link's flow: the link was used and reported.
    Reported(Reported),
    /// Another browser: nothing was used. [`ConfirmSignInLink`] continues
    /// the sign-in here, as the member named `username`.
    ConfirmationRequired { username: Option<String> },
    /// Another browser, for a step-up: only the browser of its session can
    /// use the link.
    WrongBrowser,
}

/// Continue the sign-in of a link opened in another browser than its
/// flow's, after the visitor confirmed it.
pub struct ConfirmSignInLink {
    pub link: String,
    pub ip: IpAddr,
    /// The visitor's user agent, as the web server saw it.
    pub user_agent: Option<String>,
}

/// A sign-in continued in the browser that confirmed a link.
#[derive(Debug)]
pub struct LinkConfirmed {
    /// The flow's new ID, for this browser; the old one stopped working.
    pub flow: String,
    pub reported: Reported,
}

/// Mail a code to an unverified address of the guard's member, replacing
/// the address's earlier code. Answers when it stops working (UTC).
/// `NotFound` for an address the member hasn't, `InvalidInput` for a
/// verified one.
pub struct RequestContactVerification {
    pub guard: OwnGuard,
    pub address: ContactAddressId,
}

/// Verify the guard's member's `address` with its mailed `code`.
/// [`EmailCodeError::WrongCode`] for any other code; `InvalidInput` when
/// the address became verified for another member meanwhile.
pub struct VerifyContactAddress {
    pub guard: OwnGuard,
    pub address: ContactAddressId,
    pub code: String,
}

/// Verify the address a mailed verification link was sent to, and answer
/// it. `PermissionsDenied` when the link belongs to another member.
pub struct VerifyContactLink {
    pub guard: OwnGuard,
    pub link: String,
}

/// Logs a refusal at `debug` and a failure at `error`, like the sign-in
/// flow; the flow logs its own.
fn logged<T>(result: Result<T, EmailCodeError>) -> Result<T, EmailCodeError> {
    match &result {
        Err(EmailCodeError::Internal(error)) => {
            tracing::error!(%error, "an email-code operation failed");
        }
        Err(EmailCodeError::SignIn(_)) | Ok(_) => {}
        Err(refusal) => tracing::debug!(%refusal, "refused an email-code operation"),
    }
    result
}

/// `lifetime` from now, in UTC and in Unix milliseconds.
fn expiry(lifetime: Duration) -> Result<(PrimitiveDateTime, i64), Error> {
    let at = SystemTime::now()
        .checked_add(lifetime)
        .ok_or_else(|| Error::Io(anyhow!("time out of range")))?;
    let utc = utc(at).ok_or_else(|| Error::Io(anyhow!("time out of range")))?;
    Ok((utc, instant_unix_ms(at)))
}

impl EmailCodeService {
    async fn limits(&self) -> Result<EmailCodeConfig, Error> {
        self.config
            .process(LoadConfig::<EmailCodeConfig>::new())
            .await
    }

    async fn site(&self) -> Result<SiteMetadataConfig, Error> {
        self.config
            .process(LoadConfig::<SiteMetadataConfig>::new())
            .await
    }

    /// Take one code from `key`'s bucket.
    async fn take(
        &self,
        bucket: TokenBucket<AttemptKey>,
        key: &AttemptKey,
    ) -> Result<(), EmailCodeError> {
        match self.redis.process(bucket.acquire(key, 1)).await? {
            Admission::Allowed { .. } => Ok(()),
            Admission::Denied { retry_after } => Err(EmailCodeError::RateLimited { retry_after }),
        }
    }

    /// Take one code from the client address `ip`.
    async fn admit(&self, limits: &EmailCodeConfig, ip: IpAddr) -> Result<(), EmailCodeError> {
        let bucket = address_bucket(limits.ip_max_requests, limits.ip_request_window_secs);
        match self
            .redis
            .process(bucket.acquire(address_name(ip).as_str(), 1))
            .await?
        {
            Admission::Allowed { .. } => Ok(()),
            Admission::Denied { retry_after } => Err(EmailCodeError::RateLimited { retry_after }),
        }
    }

    /// Count a try of the code of `issue`, living `ttl`: whether it is
    /// within `@auth/email_code` `max_attempts`.
    async fn try_allowed(&self, issue: Uuid, ttl: Duration) -> Result<bool, EmailCodeError> {
        let max = u64::from(self.limits().await?.max_attempts.max(1));
        let tries = self.redis.process(CountTry { issue, ttl }).await?;
        Ok(tries <= max)
    }

    /// Publish `event` without waiting for Iggy, so the answer takes as
    /// long whether or not anyone receives a code. One that fails is
    /// logged; the visitor asks again.
    fn announce(&self, event: EmailCodeIssued) {
        let publisher = self.publisher.clone();
        tokio::spawn(async move {
            if let Err(error) = publisher.publish(event).await {
                tracing::error!(%error, "could not publish a sign-in code");
            }
        });
    }

    async fn request_sign_in(
        &self,
        input: RequestSignInCode,
    ) -> Result<PrimitiveDateTime, EmailCodeError> {
        let limits = self.limits().await?;
        self.admit(&limits, input.ip).await?;
        let EmailCodeTarget {
            flow,
            member,
            key,
            code,
            link,
            step_up,
        } = self
            .sign_in
            .process(PrepareEmailCode { flow: input.flow })
            .await?;
        self.take(
            request_bucket(limits.max_requests, limits.request_window_secs),
            &key,
        )
        .await?;
        let site = self.site().await?;
        let (expires_at, expires_at_unix_ms) = expiry(SIGN_IN_CODE_LIFETIME)?;
        let issue_id = Uuid::new_v4();
        let code = code.then(email_code::generate);
        let link = link.then(|| token::generate(MAGIC_LINK_PREFIX));
        let link_hash = link.as_deref().map(token::hash);
        self.redis
            .process(SIGN_IN_CODES.put(
                &flow,
                PendingSignInCode {
                    issue_id,
                    member_id: member.map(|member| member.0),
                    code_hash: code.as_deref().map(|code| email_code::hash(issue_id, code)),
                    link_hash: link_hash.map(|hash| hash.0),
                    step_up,
                },
            ))
            .await?;
        if let Some(link_hash) = link_hash {
            self.redis
                .process(SIGN_IN_LINKS.put(&link_hash, SignInLink { flow_hash: flow.0 }))
                .await?;
        }
        if let Some(member) = member {
            self.announce(EmailCodeIssued {
                issue_id,
                member_id: member.0,
                purpose: if step_up {
                    EmailCodePurpose::StepUp
                } else {
                    EmailCodePurpose::SignIn
                },
                code,
                link: link.map(|token| email_code::sign_in_link(&site.web_origin, &token)),
                address: None,
                expires_at_unix_ms,
            });
        }
        Ok(expires_at)
    }

    async fn check(&self, input: CheckEmailCode) -> Result<Reported, EmailCodeError> {
        if input.code.len() > MAX_TYPED_CODE {
            return Err(Error::InvalidInput.into());
        }
        let attempt = self
            .sign_in
            .process(BeginAttempt {
                flow: input.flow,
                method: SignInMethod::EmailCode,
                ip: input.ip,
                user_agent: input.user_agent,
            })
            .await?;
        let flow = attempt.flow();
        let outcome = match self.redis.process(SIGN_IN_CODES.get(&flow)).await? {
            Some(pending) => {
                self.check_sign_in_code(flow, pending, attempt.member(), &input.code)
                    .await?
            }
            None => Outcome::Failed,
        };
        Ok(self
            .sign_in
            .process(ReportFactor { attempt, outcome })
            .await?)
    }

    /// Check `typed` against `flow`'s `pending` code, which the flow's
    /// `member` must have been mailed, using it up when it passes.
    async fn check_sign_in_code(
        &self,
        flow: TokenHash,
        pending: PendingSignInCode,
        member: Option<MemberId>,
        typed: &str,
    ) -> Result<Outcome, EmailCodeError> {
        let Some(stored) = pending.code_hash else {
            return Ok(Outcome::Failed);
        };
        if !self
            .try_allowed(pending.issue_id, SIGN_IN_CODE_LIFETIME)
            .await?
        {
            self.use_sign_in_code(flow, &pending).await?;
            return Ok(Outcome::Failed);
        }
        if !email_code::matches(pending.issue_id, typed, &stored) {
            return Ok(Outcome::Failed);
        }
        self.verified(flow, &pending, member).await
    }

    /// The flow's `member` was mailed `pending`: use it up and answer the
    /// member, unless another call used it first.
    async fn verified(
        &self,
        flow: TokenHash,
        pending: &PendingSignInCode,
        member: Option<MemberId>,
    ) -> Result<Outcome, EmailCodeError> {
        let Some(mailed) = pending.member_id.map(MemberId) else {
            return Ok(Outcome::Failed);
        };
        if member != Some(mailed) || !self.use_sign_in_code(flow, pending).await? {
            return Ok(Outcome::Failed);
        }
        Ok(Outcome::Verified(mailed))
    }

    /// Remove `flow`'s code and its link. Outputs whether this call removed
    /// the code.
    async fn use_sign_in_code(
        &self,
        flow: TokenHash,
        pending: &PendingSignInCode,
    ) -> Result<bool, EmailCodeError> {
        let used = self.redis.process(SIGN_IN_CODES.remove(&flow)).await?;
        if let Some(link) = pending.link_hash {
            self.redis
                .process(SIGN_IN_LINKS.remove(&TokenHash(link)))
                .await?;
        }
        Ok(used)
    }

    /// The flow `link` opens, and its code; [`EmailCodeError::LinkNotFound`]
    /// unless the link is the code's current one.
    async fn sign_in_link(
        &self,
        link: TokenHash,
    ) -> Result<(TokenHash, PendingSignInCode), EmailCodeError> {
        let target = self
            .redis
            .process(SIGN_IN_LINKS.get(&link))
            .await?
            .ok_or(EmailCodeError::LinkNotFound)?;
        let flow = TokenHash(target.flow_hash);
        let pending = self
            .redis
            .process(SIGN_IN_CODES.get(&flow))
            .await?
            .filter(|pending| pending.link_hash == Some(link.0))
            .ok_or(EmailCodeError::LinkNotFound)?;
        Ok((flow, pending))
    }

    async fn open_link(&self, input: OpenSignInLink) -> Result<LinkOpened, EmailCodeError> {
        let (flow, pending) = self.sign_in_link(token::hash(&input.link)).await?;
        let own_flow = input.flow.filter(|held| token::hash(held) == flow);
        let Some(held) = own_flow else {
            if pending.step_up {
                return Ok(LinkOpened::WrongBrowser);
            }
            let username = match pending.member_id {
                Some(member) => self
                    .membership
                    .process(FindMemberNames {
                        member: MemberId(member),
                    })
                    .await?
                    .and_then(|names| names.username),
                None => None,
            };
            return Ok(LinkOpened::ConfirmationRequired { username });
        };
        let attempt = self
            .sign_in
            .process(BeginAttempt {
                flow: held,
                method: SignInMethod::MagicLink,
                ip: input.ip,
                user_agent: input.user_agent,
            })
            .await?;
        let outcome = self.verified(flow, &pending, attempt.member()).await?;
        Ok(LinkOpened::Reported(
            self.sign_in
                .process(ReportFactor { attempt, outcome })
                .await?,
        ))
    }

    async fn confirm_link(
        &self,
        input: ConfirmSignInLink,
    ) -> Result<LinkConfirmed, EmailCodeError> {
        let (flow, pending) = self.sign_in_link(token::hash(&input.link)).await?;
        let TakenOver {
            flow: moved,
            attempt,
        } = self
            .sign_in
            .process(TakeOverFlow {
                flow,
                method: SignInMethod::MagicLink,
                ip: input.ip,
                user_agent: input.user_agent,
            })
            .await?;
        // The code stays under the flow's old ID: use it up there.
        let outcome = self.verified(flow, &pending, attempt.member()).await?;
        let reported = self
            .sign_in
            .process(ReportFactor { attempt, outcome })
            .await?;
        Ok(LinkConfirmed {
            flow: moved,
            reported,
        })
    }

    async fn request_contact(
        &self,
        input: RequestContactVerification,
    ) -> Result<PrimitiveDateTime, EmailCodeError> {
        let member = input.guard.subject().object.0;
        let address = self
            .membership
            .process(FindContactAddress {
                member,
                id: input.address,
            })
            .await?
            .ok_or(Error::NotFound)?;
        if address.verified {
            return Err(Error::InvalidInput.into());
        }
        let limits = self.limits().await?;
        let bucket = request_bucket(limits.max_requests, limits.request_window_secs);
        self.take(
            bucket,
            &AttemptKey::Identifier(identifier_hash(address.address.as_str())),
        )
        .await?;
        self.take(bucket, &AttemptKey::Member(member.0)).await?;
        let site = self.site().await?;
        let (expires_at, expires_at_unix_ms) = expiry(CONTACT_CODE_LIFETIME)?;
        let issue_id = Uuid::new_v4();
        let code = email_code::generate();
        let link = token::generate(MAGIC_LINK_PREFIX);
        let link_hash = token::hash(&link);
        self.redis
            .process(CONTACT_CODES.put(
                &ContactKey(input.address.0),
                PendingContactCode {
                    issue_id,
                    member_id: member.0,
                    code_hash: email_code::hash(issue_id, &code),
                    link_hash: link_hash.0,
                },
            ))
            .await?;
        self.redis
            .process(CONTACT_LINKS.put(
                &link_hash,
                ContactLink {
                    address_id: input.address.0,
                },
            ))
            .await?;
        self.publisher
            .publish(EmailCodeIssued {
                issue_id,
                member_id: member.0,
                purpose: EmailCodePurpose::ContactVerification,
                code: Some(code),
                link: Some(email_code::verify_link(&site.web_origin, &link)),
                address: Some(address.address.as_str().to_owned()),
                expires_at_unix_ms,
            })
            .await
            .map_err(Error::from)?;
        Ok(expires_at)
    }

    async fn verify_contact(&self, input: VerifyContactAddress) -> Result<(), EmailCodeError> {
        if input.code.len() > MAX_TYPED_CODE {
            return Err(Error::InvalidInput.into());
        }
        let action = input.guard.subject();
        let member = action.object.0;
        let pending = self
            .redis
            .process(CONTACT_CODES.get(&ContactKey(input.address.0)))
            .await?
            .filter(|pending| pending.member_id == member.0)
            .ok_or(EmailCodeError::WrongCode)?;
        if !self
            .try_allowed(pending.issue_id, CONTACT_CODE_LIFETIME)
            .await?
        {
            self.use_contact_code(input.address, &pending).await?;
            return Err(EmailCodeError::WrongCode);
        }
        if !email_code::matches(pending.issue_id, &input.code, &pending.code_hash) {
            return Err(EmailCodeError::WrongCode);
        }
        if !self.use_contact_code(input.address, &pending).await? {
            return Err(EmailCodeError::WrongCode);
        }
        self.mark_verified(&action.caller, member, input.address)
            .await
    }

    async fn verify_contact_link(
        &self,
        input: VerifyContactLink,
    ) -> Result<ContactAddressId, EmailCodeError> {
        let action = input.guard.subject();
        let member = action.object.0;
        let link = token::hash(&input.link);
        let target = self
            .redis
            .process(CONTACT_LINKS.get(&link))
            .await?
            .ok_or(EmailCodeError::LinkNotFound)?;
        let address = ContactAddressId(target.address_id);
        let pending = self
            .redis
            .process(CONTACT_CODES.get(&ContactKey(address.0)))
            .await?
            .filter(|pending| pending.link_hash == link.0)
            .ok_or(EmailCodeError::LinkNotFound)?;
        if pending.member_id != member.0 {
            return Err(Error::PermissionsDenied.into());
        }
        if !self.use_contact_code(address, &pending).await? {
            return Err(EmailCodeError::LinkNotFound);
        }
        self.mark_verified(&action.caller, member, address).await?;
        Ok(address)
    }

    /// Remove `address`'s code and its link. Outputs whether this call
    /// removed the code.
    async fn use_contact_code(
        &self,
        address: ContactAddressId,
        pending: &PendingContactCode,
    ) -> Result<bool, EmailCodeError> {
        let used = self
            .redis
            .process(CONTACT_CODES.remove(&ContactKey(address.0)))
            .await?;
        self.redis
            .process(CONTACT_LINKS.remove(&TokenHash(pending.link_hash)))
            .await?;
        Ok(used)
    }

    /// Mark `member`'s `address` verified, as `caller` did.
    async fn mark_verified(
        &self,
        caller: &Caller,
        member: MemberId,
        address: ContactAddressId,
    ) -> Result<(), EmailCodeError> {
        self.members
            .process(MarkContactAddressVerified { member, address })
            .await?;
        AuditRecord::new(CONTACT_ADDRESS_VERIFIED)
            .caller(caller)
            .subject(Subject::Member(member.0))
            .detail("address_id", address.0.to_string())
            .publish(&self.publisher)
            .await
            .map_err(Error::from)?;
        Ok(())
    }
}

impl Processor<RequestSignInCode> for EmailCodeService {
    type Output = PrimitiveDateTime;
    type Error = EmailCodeError;

    // No `err` here or below: `logged` reports refusals at `debug`.
    #[tracing::instrument(skip_all)]
    async fn process(&self, input: RequestSignInCode) -> Result<PrimitiveDateTime, EmailCodeError> {
        logged(self.request_sign_in(input).await)
    }
}

impl Processor<CheckEmailCode> for EmailCodeService {
    type Output = Reported;
    type Error = EmailCodeError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: CheckEmailCode) -> Result<Reported, EmailCodeError> {
        logged(self.check(input).await)
    }
}

impl Processor<OpenSignInLink> for EmailCodeService {
    type Output = LinkOpened;
    type Error = EmailCodeError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: OpenSignInLink) -> Result<LinkOpened, EmailCodeError> {
        logged(self.open_link(input).await)
    }
}

impl Processor<ConfirmSignInLink> for EmailCodeService {
    type Output = LinkConfirmed;
    type Error = EmailCodeError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: ConfirmSignInLink) -> Result<LinkConfirmed, EmailCodeError> {
        logged(self.confirm_link(input).await)
    }
}

impl Processor<RequestContactVerification> for EmailCodeService {
    type Output = PrimitiveDateTime;
    type Error = EmailCodeError;

    #[tracing::instrument(skip_all)]
    async fn process(
        &self,
        input: RequestContactVerification,
    ) -> Result<PrimitiveDateTime, EmailCodeError> {
        logged(self.request_contact(input).await)
    }
}

impl Processor<VerifyContactAddress> for EmailCodeService {
    type Output = ();
    type Error = EmailCodeError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: VerifyContactAddress) -> Result<(), EmailCodeError> {
        logged(self.verify_contact(input).await)
    }
}

impl Processor<VerifyContactLink> for EmailCodeService {
    type Output = ContactAddressId;
    type Error = EmailCodeError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: VerifyContactLink) -> Result<ContactAddressId, EmailCodeError> {
        logged(self.verify_contact_link(input).await)
    }
}
