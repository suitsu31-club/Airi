//! `PasskeyService`: passkeys (WebAuthn), registered by a signed-in member
//! and checked in the sign-in flow.
//!
//! The relying party is the web frontend: its ID is the host of
//! `@base/site_metadata`'s `web_origin`, and only that origin may answer a
//! ceremony. Changing the host strands every registered passkey.
//!
//! A ceremony takes two calls. The first stores its challenge in Redis
//! ([`REGISTRATIONS`] by session, [`ASSERTIONS`] by flow) and returns the
//! options for the browser's `navigator.credentials` call; the second takes
//! the challenge, which works once and runs out after
//! [`CEREMONY_LIFETIME`], and checks the browser's answer with webauthn-rs.
//!
//! Every passkey requires user verification, when it is registered and at
//! every sign-in, so it counts as two factors
//! ([`SignInMethod::multi_factor`]). It is registered as a discoverable
//! credential, so signing in needs no identifier: the authenticator offers
//! the site's passkeys and the one chosen names its member. Signing in
//! follows the flow's sequence: [`BeginAttempt`], check the passkey,
//! [`ReportFactor`] with the member it belongs to.
//!
//! A member registers and removes passkeys only after authenticating within
//! [`STEP_UP_MAX_AGE_SECS`](crate::services::STEP_UP_MAX_AGE_SECS), and
//! can't remove its last way to sign in: its last passkey goes only while
//! it has a password or a linked upstream account.
//!
//! An invited member, who has no session, registers its first passkey in an
//! enrolment flow instead ([`StartPasskeyEnrolment`],
//! [`FinishPasskeyEnrolment`]): the passkey activates the member and counts
//! in the flow, which then signs it in.

use crate::entities::db::passkey::{
    DeletePasskey, FindPasskeyByCredentialId, InsertPasskey, ListPasskeysOfMember,
    LockPasskeysOfMember, PasskeyEntity, RecordPasskeyUse, SetPasskeyName,
};
use crate::entities::db::password::{FindPassword, PasswordEntity};
use crate::entities::db::upstream_identity::{
    LockUpstreamIdentitiesOfMember, UpstreamIdentityEntity,
};
use crate::entities::redis::SessionKey;
use crate::entities::redis::passkey::{
    ASSERTIONS, AUTHENTICATOR_TIMEOUT, ENROLMENTS, PendingCeremony, REGISTRATIONS,
};
use crate::events::audit::{PASSKEY_ADDED, PASSKEY_REMOVED};
use crate::services::enrolment::{ActivateEnrolment, Activation, EnrolmentService};
use crate::services::sign_in::{
    BeginAttempt, FindEnrolment, FindStep, Outcome, ReportFactor, Reported, SignInError,
    SignInService,
};
use crate::services::{OwnGuard, SteppedUpGuard, now_utc};
use crate::utils::method::SignInMethod;
use crate::utils::name::ValidCredentialName;
use crate::utils::token;
use anyhow::anyhow;
use base::Error;
use base::config::SiteMetadataConfig;
use base::entities::redis::RedisDb;
use base::events::audit::AuditRecord;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::services::query::{FindMemberNames, MembershipQueryService};
use rebac::Subject;
use serde::Serialize;
use serde::de::DeserializeOwned;
use sqlx::Postgres;
use sqlx::types::Json;
use std::net::IpAddr;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::redis::Name;
use wakuwaku::entity::redis::collection::cache::Cache;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::sqlx::transaction::{
    Either, Transaction, Tx, TxEnd, TxFlow, TxOutput, TxState,
};
use wakuwaku::entity::{Db, ReadWrite, tx_effect};
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::Proven;
use webauthn_rs::prelude::{
    CreationChallengeResponse, Credential, DiscoverableAuthentication, Passkey,
    PasskeyRegistration, PublicKeyCredential, RegisterPublicKeyCredential, Url, Webauthn,
    WebauthnBuilder,
};
use webauthn_rs_proto::ResidentKeyRequirement;

/// Registers, lists, renames and removes passkeys, and checks them in the
/// sign-in flow.
#[derive(Clone)]
pub struct PasskeyService {
    db: Db<PgSource, ReadWrite>,
    redis: RedisDb<ReadWrite>,
    config: ConfigLoader,
    sign_in: SignInService,
    membership: MembershipQueryService,
    enrolments: EnrolmentService,
    publisher: Publisher,
}

impl PasskeyService {
    pub const fn new(
        db: Db<PgSource, ReadWrite>,
        redis: RedisDb<ReadWrite>,
        config: ConfigLoader,
        sign_in: SignInService,
        membership: MembershipQueryService,
        enrolments: EnrolmentService,
        publisher: Publisher,
    ) -> Self {
        Self {
            db,
            redis,
            config,
            sign_in,
            membership,
            enrolments,
            publisher,
        }
    }
}

/// A passkey, without its key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasskeyView {
    pub id: Uuid,
    pub member: MemberId,
    pub name: String,
    /// It may be synced between devices or backed up.
    pub backup_eligible: bool,
    /// It is synced or backed up, as of its last use.
    pub backup_state: bool,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC. `None`: never used to sign in.
    pub last_used_at: Option<PrimitiveDateTime>,
}

impl From<PasskeyEntity> for PasskeyView {
    fn from(row: PasskeyEntity) -> Self {
        Self {
            id: row.id,
            member: row.member_id,
            name: row.name,
            backup_eligible: row.backup_eligible,
            backup_state: row.backup_state,
            created_at: row.created_at,
            last_used_at: row.last_used_at,
        }
    }
}

/// Why a passkey operation was refused.
#[derive(Debug, thiserror::Error)]
pub enum PasskeyError {
    /// No ceremony waits for this answer: none began, it ran out, or it
    /// was finished.
    #[error("no passkey ceremony in progress")]
    NoCeremony,
    /// Removing the passkey would leave its member no way to sign in.
    #[error("the last way to sign in can't be removed")]
    LastSignInMethod,
    /// The enrolled member could not be activated: its username is taken,
    /// or it is no longer invited. The passkey was removed again.
    #[error("the enrolled member could not be activated")]
    NotActivated,
    #[error(transparent)]
    SignIn(#[from] SignInError),
    #[error(transparent)]
    Internal(#[from] Error),
}

impl From<redis::RedisError> for PasskeyError {
    fn from(error: redis::RedisError) -> Self {
        Self::Internal(error.into())
    }
}

impl From<sqlx::Error> for PasskeyError {
    fn from(error: sqlx::Error) -> Self {
        Self::Internal(error.into())
    }
}

impl From<PasskeyError> for tonic::Status {
    fn from(error: PasskeyError) -> Self {
        match error {
            PasskeyError::NoCeremony => {
                tonic::Status::failed_precondition("no passkey ceremony in progress")
            }
            PasskeyError::LastSignInMethod => {
                tonic::Status::failed_precondition("the last way to sign in can't be removed")
            }
            PasskeyError::NotActivated => {
                tonic::Status::failed_precondition("the member could not be activated")
            }
            PasskeyError::SignIn(error) => error.into(),
            PasskeyError::Internal(error) => error.into(),
        }
    }
}

/// Begin registering a passkey for the guard's member, in the session the
/// call was made with. Answers the `CreationChallengeResponse` to pass to
/// `navigator.credentials.create()`, as JSON. Beginning again replaces a
/// registration in progress.
pub struct StartRegistration {
    pub guard: SteppedUpGuard,
}

/// Finish the session's registration with the browser's answer
/// (`credential`, a `PublicKeyCredential` as JSON), naming the passkey.
/// `InvalidInput` when the answer is malformed or not accepted, or the
/// passkey is registered already.
pub struct FinishRegistration {
    pub guard: SteppedUpGuard,
    pub name: Proven<String, ValidCredentialName>,
    pub credential: String,
}

/// The guard's member's passkeys, oldest first.
pub struct ListPasskeys {
    pub guard: OwnGuard,
}

/// Rename `passkey` of the guard's member. `NotFound` if it has no such
/// passkey.
pub struct RenamePasskey {
    pub guard: OwnGuard,
    pub passkey: Uuid,
    pub name: Proven<String, ValidCredentialName>,
}

/// Remove `passkey` of the guard's member. `NotFound` if it has no such
/// passkey.
pub struct RemovePasskey {
    pub guard: SteppedUpGuard,
    pub passkey: Uuid,
}

/// Begin checking a passkey in `flow`. Answers the
/// `RequestChallengeResponse` to pass to `navigator.credentials.get()`, as
/// JSON. [`SignInError::MethodNotOffered`] unless the flow's step offers
/// passkeys. Beginning again replaces the flow's challenge.
pub struct StartPasskeySignIn {
    pub flow: String,
}

/// Check the browser's answer (`credential`, a `PublicKeyCredential` as
/// JSON) against `flow`'s challenge, and report it to the flow. `ip` is
/// the visitor's address, as the web server saw it.
pub struct FinishPasskeySignIn {
    pub flow: String,
    pub credential: String,
    pub ip: IpAddr,
    /// The visitor's user agent, as the web server saw it.
    pub user_agent: Option<String>,
}

/// Begin registering the first passkey of `flow`'s enrolment. Answers the
/// `CreationChallengeResponse` for `navigator.credentials.create()`, as
/// JSON. [`SignInError::MethodNotOffered`] unless the step offers passkeys
/// (an unnamed enrolment offers nothing). Beginning again replaces the
/// challenge.
pub struct StartPasskeyEnrolment {
    pub flow: String,
}

/// Finish it with the browser's answer, name the passkey, activate the
/// member and report the passkey to the flow. `InvalidInput` for a refused
/// answer or a flow that enrols nobody; [`PasskeyError::NotActivated`] when
/// the member can't be activated (its username is taken, or it is no
/// longer invited); the passkey is then removed again.
pub struct FinishPasskeyEnrolment {
    pub flow: String,
    pub name: Proven<String, ValidCredentialName>,
    pub credential: String,
    pub ip: IpAddr,
    /// The visitor's user agent, as the web server saw it.
    pub user_agent: Option<String>,
}

/// The relying party `site` describes: the web frontend's origin, with its
/// host as the ID. `None` for an origin WebAuthn refuses, such as an IP
/// address.
pub(crate) fn relying_party(site: &SiteMetadataConfig) -> Option<Webauthn> {
    let origin = Url::parse(site.web_origin.as_str()).ok()?;
    let id = origin.domain()?;
    WebauthnBuilder::new(id, &origin)
        .ok()?
        .rp_name(&site.site_name)
        .timeout(AUTHENTICATOR_TIMEOUT)
        .build()
        .ok()
}

/// Ask the authenticator for a discoverable credential, so the passkey
/// signs in without an identifier. webauthn-rs registers passkeys as
/// discoverable only when the authenticator chooses to.
fn require_discoverable(options: &mut CreationChallengeResponse) {
    if let Some(selection) = options.public_key.authenticator_selection.as_mut() {
        selection.resident_key = Some(ResidentKeyRequirement::Required);
        selection.require_resident_key = true;
    }
}

/// `value` as JSON. Only webauthn-rs types go through it, and they always
/// serialize.
fn encode<T: Serialize>(value: &T) -> Result<String, Error> {
    serde_json::to_string(value).map_err(|error| Error::BusinessPanic(error.into()))
}

/// The ceremony state `json` holds, as [`encode`] wrote it.
fn decode<T: DeserializeOwned>(json: &str) -> Result<T, Error> {
    serde_json::from_str(json).map_err(|error| Error::BusinessPanic(error.into()))
}

/// A webauthn-rs failure on our own side, such as a bad configuration.
fn webauthn_failure(error: webauthn_rs::prelude::WebauthnError) -> Error {
    Error::BusinessPanic(anyhow!("webauthn: {error}"))
}

/// Logs a refusal at `debug` and a failure at `error`, like the sign-in
/// flow; the flow logs its own.
fn logged<T>(result: Result<T, PasskeyError>) -> Result<T, PasskeyError> {
    match &result {
        Err(PasskeyError::Internal(error)) => {
            tracing::error!(%error, "a passkey operation failed");
        }
        Err(PasskeyError::SignIn(_)) | Ok(_) => {}
        Err(refusal) => tracing::debug!(%refusal, "refused a passkey operation"),
    }
    result
}

impl PasskeyService {
    async fn relying_party(&self) -> Result<Webauthn, Error> {
        let site = self
            .config
            .process(LoadConfig::<SiteMetadataConfig>::new())
            .await?;
        relying_party(&site).ok_or_else(|| {
            Error::BusinessPanic(anyhow!(
                "web_origin {} can't be a WebAuthn relying party",
                site.web_origin.as_str()
            ))
        })
    }

    /// Take the ceremony `name` from `ceremonies`. Of two concurrent calls,
    /// only the one that removes it gets it.
    async fn take<N: Name + ?Sized>(
        &self,
        ceremonies: Cache<N, PendingCeremony>,
        name: &N,
    ) -> Result<PendingCeremony, PasskeyError> {
        let pending = self
            .redis
            .process(ceremonies.get(name))
            .await?
            .ok_or(PasskeyError::NoCeremony)?;
        if self.redis.process(ceremonies.remove(name)).await? {
            Ok(pending)
        } else {
            Err(PasskeyError::NoCeremony)
        }
    }

    async fn start_registration(&self, input: StartRegistration) -> Result<String, PasskeyError> {
        let action = input.guard.subject();
        let member = action.object.0;
        let names = self
            .membership
            .process(FindMemberNames { member })
            .await?
            .ok_or(Error::NotFound)?;
        let user_name = names.username.unwrap_or_else(|| member.0.to_string());
        let display_name = names.display_name.unwrap_or_else(|| user_name.clone());
        let registered = self
            .db
            .process(ListPasskeysOfMember { member_id: member })
            .await?
            .into_iter()
            .map(|row| row.credential_id)
            .collect();
        let (mut options, state) = self
            .relying_party()
            .await?
            .start_passkey_registration(member.0, &user_name, &display_name, Some(registered))
            .map_err(webauthn_failure)?;
        require_discoverable(&mut options);
        self.redis
            .process(REGISTRATIONS.put(
                &SessionKey(action.caller.credential()),
                PendingCeremony {
                    state: encode(&state)?,
                },
            ))
            .await?;
        Ok(encode(&options)?)
    }

    async fn finish_registration(
        &self,
        input: FinishRegistration,
    ) -> Result<PasskeyView, PasskeyError> {
        let action = input.guard.subject();
        let member = action.object.0;
        let pending = self
            .take(REGISTRATIONS, &SessionKey(action.caller.credential()))
            .await?;
        let state: PasskeyRegistration = decode(&pending.state)?;
        let passkey = self.registered(&state, &input.credential).await?;
        let row = self
            .insert(member, passkey, input.name.subject().clone())
            .await?;
        AuditRecord::new(PASSKEY_ADDED)
            .caller(&action.caller)
            .subject(Subject::Member(member.0))
            .detail("passkey_id", row.id.to_string())
            .detail("enrolment", false)
            .publish(&self.publisher)
            .await
            .map_err(Error::from)?;
        Ok(row.into())
    }

    /// The passkey the browser's answer `credential` to the registration
    /// `state` registers. `InvalidInput` when it is malformed or refused.
    async fn registered(
        &self,
        state: &PasskeyRegistration,
        credential: &str,
    ) -> Result<Passkey, Error> {
        let answer: RegisterPublicKeyCredential =
            serde_json::from_str(credential).map_err(|_| Error::InvalidInput)?;
        self.relying_party()
            .await?
            .finish_passkey_registration(&answer, state)
            .map_err(|error| {
                tracing::debug!(%error, "refused a passkey registration");
                Error::InvalidInput
            })
    }

    /// Store `passkey` as `member`'s, named `name`. `InvalidInput` when it
    /// is registered already; `NotFound` for an unknown member.
    async fn insert(
        &self,
        member: MemberId,
        passkey: Passkey,
        name: String,
    ) -> Result<PasskeyEntity, Error> {
        let credential = Credential::from(passkey);
        self.db
            .process(InsertPasskey {
                id: Uuid::now_v7(),
                member_id: member,
                credential_id: credential.cred_id.clone(),
                sign_count: i64::from(credential.counter),
                backup_eligible: credential.backup_eligible,
                backup_state: credential.backup_state,
                credential: Json(Passkey::from(credential)),
                name,
                at: now_utc()?,
            })
            .await
            .map_err(|error| match &error {
                sqlx::Error::Database(db) if db.is_unique_violation() => Error::InvalidInput,
                sqlx::Error::Database(db) if db.is_foreign_key_violation() => Error::NotFound,
                _ => Error::from(error),
            })
    }

    async fn start_enrolment(&self, input: StartPasskeyEnrolment) -> Result<String, PasskeyError> {
        let view = self
            .sign_in
            .process(FindEnrolment {
                flow: input.flow.clone(),
            })
            .await?;
        if !view.step.methods().contains(&SignInMethod::Passkey) {
            return Err(SignInError::MethodNotOffered.into());
        }
        // A step that offers methods has a username.
        let user_name = view.username.ok_or(Error::InvalidInput)?;
        let display_name = view.display_name.unwrap_or_else(|| user_name.clone());
        // The user handle is the member ID, which `check` compares.
        let (mut options, state) = self
            .relying_party()
            .await?
            .start_passkey_registration(view.member.0, &user_name, &display_name, None)
            .map_err(webauthn_failure)?;
        require_discoverable(&mut options);
        self.redis
            .process(ENROLMENTS.put(
                &token::hash(&input.flow),
                PendingCeremony {
                    state: encode(&state)?,
                },
            ))
            .await?;
        Ok(encode(&options)?)
    }

    async fn finish_enrolment(
        &self,
        input: FinishPasskeyEnrolment,
    ) -> Result<Reported, PasskeyError> {
        let attempt = self
            .sign_in
            .process(BeginAttempt {
                flow: input.flow,
                method: SignInMethod::Passkey,
                ip: input.ip,
                user_agent: input.user_agent,
            })
            .await?;
        let enrolment = attempt.enrolment().cloned().ok_or(Error::InvalidInput)?;
        let pending = self.take(ENROLMENTS, &attempt.flow()).await?;
        let state: PasskeyRegistration = decode(&pending.state)?;
        let passkey = self.registered(&state, &input.credential).await?;
        let member = MemberId(enrolment.member);
        let row = self
            .insert(member, passkey, input.name.subject().clone())
            .await?;
        let activated = self
            .enrolments
            .process(ActivateEnrolment {
                enrolment,
                fallback_display_name: None,
            })
            .await;
        let failure = match activated {
            Ok(Activation::Activated) => None,
            Ok(Activation::AlreadyActive) | Err(Error::InvalidInput) => {
                Some(PasskeyError::NotActivated)
            }
            Err(error) => Some(error.into()),
        };
        if let Some(failure) = failure {
            // The member stays invited, with no credential: the enrolment
            // can be tried again.
            self.db.process(DeletePasskey { id: row.id }).await?;
            return Err(failure);
        }
        AuditRecord::new(PASSKEY_ADDED)
            .actor(Subject::Member(member.0), None)
            .subject(Subject::Member(member.0))
            .flow(attempt.flow_id())
            .client(attempt.ip(), attempt.user_agent())
            .detail("passkey_id", row.id.to_string())
            .detail("enrolment", true)
            .publish(&self.publisher)
            .await
            .map_err(Error::from)?;
        Ok(self
            .sign_in
            .process(ReportFactor {
                attempt,
                outcome: Outcome::Verified(member),
            })
            .await?)
    }

    async fn start_sign_in(&self, input: StartPasskeySignIn) -> Result<String, PasskeyError> {
        let flow = token::hash(&input.flow);
        let step = self.sign_in.process(FindStep { flow: input.flow }).await?;
        if !step.methods().contains(&SignInMethod::Passkey) {
            return Err(SignInError::MethodNotOffered.into());
        }
        let (mut options, state) = self
            .relying_party()
            .await?
            .start_discoverable_authentication()
            .map_err(webauthn_failure)?;
        // webauthn-rs asks for the autofill (conditional) mediation only;
        // the page picks the mediation it shows.
        options.mediation = None;
        self.redis
            .process(ASSERTIONS.put(
                &flow,
                PendingCeremony {
                    state: encode(&state)?,
                },
            ))
            .await?;
        Ok(encode(&options)?)
    }

    async fn finish_sign_in(&self, input: FinishPasskeySignIn) -> Result<Reported, PasskeyError> {
        let flow = token::hash(&input.flow);
        let attempt = self
            .sign_in
            .process(BeginAttempt {
                flow: input.flow,
                method: SignInMethod::Passkey,
                ip: input.ip,
                user_agent: input.user_agent,
            })
            .await?;
        let pending = self.take(ASSERTIONS, &flow).await?;
        let outcome = self.check(&pending, &input.credential).await?;
        Ok(self
            .sign_in
            .process(ReportFactor { attempt, outcome })
            .await?)
    }

    /// Check the browser's answer `credential` to the challenge `pending`,
    /// and record the use of the passkey that passed.
    async fn check(&self, pending: &PendingCeremony, credential: &str) -> Result<Outcome, Error> {
        let state: DiscoverableAuthentication = decode(&pending.state)?;
        let Ok(answer) = serde_json::from_str::<PublicKeyCredential>(credential) else {
            return Ok(Outcome::Failed);
        };
        let webauthn = self.relying_party().await?;
        let Ok((user, credential_id)) = webauthn.identify_discoverable_authentication(&answer)
        else {
            return Ok(Outcome::Failed);
        };
        let Some(row) = self
            .db
            .process(FindPasskeyByCredentialId {
                credential_id: credential_id.to_vec(),
            })
            .await?
        else {
            return Ok(Outcome::Failed);
        };
        // The user handle is the member ID the passkey was registered for.
        if row.member_id.0 != user {
            return Ok(Outcome::Failed);
        }
        let Json(mut passkey) = row.credential;
        let result = match webauthn.finish_discoverable_authentication_v2(&answer, state, &passkey)
        {
            Ok(result) => result,
            Err(error) => {
                tracing::debug!(%error, passkey = %row.id, "refused a passkey");
                return Ok(Outcome::Failed);
            }
        };
        // webauthn-rs requires it already; it is what makes a passkey two
        // factors.
        if !result.user_verified() {
            return Ok(Outcome::Failed);
        }
        passkey.update_credential(&result);
        // webauthn-rs checked the counter against the row read above; the
        // update checks it again against whatever another sign-in wrote
        // since, so two answers with one counter can't both pass.
        let recorded = self
            .db
            .process(RecordPasskeyUse {
                id: row.id,
                credential: Json(passkey),
                sign_count: i64::from(result.counter()),
                backup_eligible: row.backup_eligible || result.backup_eligible(),
                backup_state: result.backup_state(),
                at: now_utc()?,
            })
            .await?;
        if !recorded {
            tracing::warn!(passkey = %row.id, "refused a passkey whose counter went back: it may be cloned");
            return Ok(Outcome::Failed);
        }
        Ok(Outcome::Verified(row.member_id))
    }
}

/// A removal, from locking the member's passkeys to deleting one.
enum RemoveFlow {
    Start { member: MemberId, passkey: Uuid },
    End(TxEnd<RemoveFlow>),
}

tx_effect! {
    enum RemoveEffect { write PasskeyEntity, write UpstreamIdentityEntity, read PasswordEntity }
}

impl From<TxEnd<RemoveFlow>> for RemoveFlow {
    fn from(end: TxEnd<RemoveFlow>) -> Self {
        Self::End(end)
    }
}

const fn refuse(error: PasskeyError) -> RemoveFlow {
    RemoveFlow::End(TxEnd::Rollback {
        output: error,
        report: (),
    })
}

impl TxFlow for RemoveFlow {
    type Capability = RemoveEffect;
    type Database = Postgres;
    type Commit = ();
    type Abort = PasskeyError;
    type Report = ();

    async fn step(tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let (member, passkey) = match state {
            Self::Start { member, passkey } => (member, passkey),
            end @ Self::End(_) => return tx.end(end).await,
        };
        // Locking every passkey of the member serializes removals, so two
        // at once can't take the last two. Unlinking an upstream account
        // takes the same lock first.
        let (mut tx, locked) = tx.run(LockPasskeysOfMember { member_id: member }).await;
        let locked = match locked {
            Ok(locked) => locked,
            Err(error) => return tx.end(refuse(error.into())).await,
        };
        if !locked.contains(&passkey) {
            return tx.end(refuse(Error::NotFound.into())).await;
        }
        if locked.len() < 2 {
            let (next, linked) = tx
                .run(LockUpstreamIdentitiesOfMember { member_id: member })
                .await;
            tx = next;
            let linked = match linked {
                Ok(linked) => !linked.is_empty(),
                Err(error) => return tx.end(refuse(error.into())).await,
            };
            // A password is never removed, so it needs no lock.
            let (next, password) = tx.run(FindPassword { member_id: member }).await;
            tx = next;
            match password {
                Ok(Some(_)) => {}
                Ok(None) if linked => {}
                Ok(None) => return tx.end(refuse(PasskeyError::LastSignInMethod)).await,
                Err(error) => return tx.end(refuse(error.into())).await,
            }
        }
        let (tx, deleted) = tx.run(DeletePasskey { id: passkey }).await;
        let end = match deleted {
            Ok(()) => Self::End(TxEnd::Commit {
                output: (),
                report: (),
            }),
            Err(error) => refuse(error.into()),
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

impl Processor<StartRegistration> for PasskeyService {
    type Output = String;
    type Error = PasskeyError;

    // No `err` here or below: `logged` reports refusals at `debug`.
    #[tracing::instrument(skip_all)]
    async fn process(&self, input: StartRegistration) -> Result<String, PasskeyError> {
        logged(self.start_registration(input).await)
    }
}

impl Processor<FinishRegistration> for PasskeyService {
    type Output = PasskeyView;
    type Error = PasskeyError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: FinishRegistration) -> Result<PasskeyView, PasskeyError> {
        logged(self.finish_registration(input).await)
    }
}

impl Processor<ListPasskeys> for PasskeyService {
    type Output = Vec<PasskeyView>;
    type Error = PasskeyError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: ListPasskeys) -> Result<Vec<PasskeyView>, PasskeyError> {
        let member_id = input.guard.subject().object.0;
        let rows = self.db.process(ListPasskeysOfMember { member_id }).await;
        logged(rows.map_err(PasskeyError::from))
            .map(|rows| rows.into_iter().map(PasskeyView::from).collect())
    }
}

impl Processor<RenamePasskey> for PasskeyService {
    type Output = PasskeyView;
    type Error = PasskeyError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: RenamePasskey) -> Result<PasskeyView, PasskeyError> {
        let renamed = self
            .db
            .process(SetPasskeyName {
                id: input.passkey,
                member_id: input.guard.subject().object.0,
                name: input.name.subject().clone(),
            })
            .await
            .map_err(PasskeyError::from)
            .and_then(|row| Ok(row.ok_or(Error::NotFound)?.into()));
        logged(renamed)
    }
}

impl Processor<RemovePasskey> for PasskeyService {
    type Output = ();
    type Error = PasskeyError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: RemovePasskey) -> Result<(), PasskeyError> {
        let action = input.guard.subject();
        let member = action.object.0;
        let outcome = self
            .db
            .process(Transaction(RemoveFlow::Start {
                member,
                passkey: input.passkey,
            }))
            .await;
        let removed = match outcome {
            Ok(TxOutput::Committed(())) => Ok(()),
            Ok(TxOutput::RolledBack(error)) => Err(error),
            Err(error) => Err(Error::from(error).into()),
        };
        if removed.is_ok() {
            let recorded = AuditRecord::new(PASSKEY_REMOVED)
                .caller(&action.caller)
                .subject(Subject::Member(member.0))
                .detail("passkey_id", input.passkey.to_string())
                .publish(&self.publisher)
                .await;
            return logged(recorded.map_err(|error| Error::from(error).into()));
        }
        logged(removed)
    }
}

impl Processor<StartPasskeySignIn> for PasskeyService {
    type Output = String;
    type Error = PasskeyError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: StartPasskeySignIn) -> Result<String, PasskeyError> {
        logged(self.start_sign_in(input).await)
    }
}

impl Processor<FinishPasskeySignIn> for PasskeyService {
    type Output = Reported;
    type Error = PasskeyError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: FinishPasskeySignIn) -> Result<Reported, PasskeyError> {
        logged(self.finish_sign_in(input).await)
    }
}

impl Processor<StartPasskeyEnrolment> for PasskeyService {
    type Output = String;
    type Error = PasskeyError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: StartPasskeyEnrolment) -> Result<String, PasskeyError> {
        logged(self.start_enrolment(input).await)
    }
}

impl Processor<FinishPasskeyEnrolment> for PasskeyService {
    type Output = Reported;
    type Error = PasskeyError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: FinishPasskeyEnrolment) -> Result<Reported, PasskeyError> {
        logged(self.finish_enrolment(input).await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base::config::WebOrigin;

    fn site(origin: &str) -> SiteMetadataConfig {
        SiteMetadataConfig {
            web_origin: WebOrigin::try_from(origin.to_owned()).unwrap(),
            ..SiteMetadataConfig::default()
        }
    }

    #[test]
    fn the_web_origin_is_the_relying_party() {
        for origin in ["https://id.example.com", "http://localhost:5173"] {
            let webauthn = relying_party(&site(origin)).unwrap();
            assert_eq!(
                webauthn.get_allowed_origins(),
                [Url::parse(origin).unwrap()]
            );
        }
        // WebAuthn binds credentials to a domain, never to an address.
        assert!(relying_party(&site("http://127.0.0.1:5173")).is_none());
    }

    #[test]
    fn registration_asks_for_a_discoverable_credential() {
        let webauthn = relying_party(&site("https://id.example.com")).unwrap();
        let (mut options, _) = webauthn
            .start_passkey_registration(Uuid::nil(), "ann", "Ann", None)
            .unwrap();
        require_discoverable(&mut options);
        let selection = options.public_key.authenticator_selection.unwrap();
        assert_eq!(
            selection.resident_key,
            Some(ResidentKeyRequirement::Required)
        );
        assert!(selection.require_resident_key);
    }
}
