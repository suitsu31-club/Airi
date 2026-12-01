//! `MemberService`: the member directory and its lifecycle.
//!
//! A member is `invited` (by #20's enrolment, until it activates), `active`,
//! `suspended`, or `deleted`: a restorable tombstone that keeps its
//! username, contact addresses, memberships and grants until the purge job
//! deletes it. Every transition is a transaction flow that reports the
//! member, so the permission cache forgets it at once.
//!
//! Guarded operations take the handler's proof ([`Guard`]); typed values come
//! proven by the [text rules](crate::utils::text). Root keeps at least one
//! active holder: suspending or deleting the last one is `InvalidInput`.

use crate::config::MembershipConfig;
use crate::entities::db::contact_address::{
    ClearNotificationContactAddress, ClearPrimaryContactAddress, ContactAddressEntity,
    DeleteContactAddress, InsertContactAddress, ListContactAddresses,
    MarkNotificationContactAddress, MarkPrimaryContactAddress, SetContactAddressVerified,
};
use crate::entities::db::grant::OrganizationRoleGrantEntity;
use crate::entities::db::lock::{AdvisoryXactLock, ROOT_HOLDERS_LOCK};
use crate::entities::db::member::{
    ActivateInvitedMember, FindMember, InsertMember, ListMembers as ListMemberRows, LockMember,
    MemberEntity, MemberRootGrants, SetMemberProfile, SetMemberState, SetMemberUsername,
};
use crate::entities::db::root_holders::OtherActiveRootHolders;
use crate::entities::db::subject::{
    DeleteSubject, InsertSubject, SubjectEntity, SubjectId, SubjectKind,
};
use crate::events::member::{
    MemberActivated, MemberCreated, MemberDeleted, MemberPurged, MemberReinstated, MemberRestored,
    MemberSuspended, MemberUpdated,
};
use crate::permissions::{ChangeUsername, ReadMembers, WriteMembers};
use crate::services::access::{Allowed, Guard, MemberObject, SelfOr, via_permission};
use crate::services::authz_cache::{AuthzReport, MembershipDb, committed};
use crate::services::page::{Page, PageRequest};
use crate::utils::text::{ValidDisplayName, ValidLocale, ValidUsername};
use crate::utils::time::{unix_ms, utc};
use anyhow::anyhow;
use base::Error;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use rebac::Organization;
use sqlx::Postgres;
use std::collections::HashMap;
use std::time::SystemTime;
use time::PrimitiveDateTime;
use type_safe_data::mail::EmailAddress;
use wakuwaku::entity::sqlx::transaction::{Either, Transaction, Tx, TxEnd, TxFlow, TxState};
use wakuwaku::entity::tx_effect;
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::Proven;

pub use crate::entities::db::contact_address::ContactAddressId;
pub use crate::entities::db::member::{MemberId, MemberState};

/// Run a query in a flow's `step` on the `mut` transaction `$tx`, and
/// evaluate to its output; on an error, end the flow with a rollback whose
/// output is the error mapped by `$map` (default: [`Error::from`]).
macro_rules! try_run {
    ($tx:ident, $query:expr) => {
        $crate::services::member::try_run!($tx, $query, ::base::Error::from)
    };
    ($tx:ident, $query:expr, $map:expr) => {{
        let (next, result) = $tx.run($query).await;
        $tx = next;
        match result {
            Ok(value) => value,
            Err(error) => {
                return $tx
                    .end(Self::End($crate::services::authz_cache::rollback(($map)(
                        error,
                    ))))
                    .await;
            }
        }
    }};
}

/// End a flow's `step` with a rollback whose output is `$error`.
macro_rules! bail {
    ($tx:ident, $error:expr) => {
        return $tx
            .end(Self::End($crate::services::authz_cache::rollback($error)))
            .await
    };
}

pub(crate) use {bail, try_run};

/// The member directory: creates members, changes their profile and moves
/// them through their lifecycle.
#[derive(Clone)]
pub struct MemberService {
    db: MembershipDb,
    publisher: Publisher,
    config: ConfigLoader,
}

impl MemberService {
    /// `config` gives the purge delay announced by [`MemberDeleted`].
    pub const fn new(db: MembershipDb, publisher: Publisher, config: ConfigLoader) -> Self {
        Self {
            db,
            publisher,
            config,
        }
    }
}

/// A member's email address, as the directory shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactAddressView {
    pub id: ContactAddressId,
    pub address: EmailAddress,
    pub verified: bool,
    pub is_primary: bool,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// Notices go to this address only; at most one per member, and only a
    /// verified one.
    pub is_notification: bool,
}

impl From<ContactAddressEntity> for ContactAddressView {
    fn from(row: ContactAddressEntity) -> Self {
        Self {
            id: row.id,
            address: row.address,
            verified: row.verified,
            is_primary: row.is_primary,
            created_at: row.created_at,
            is_notification: row.is_notification,
        }
    }
}

/// A member, as the directory shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberView {
    pub id: MemberId,
    pub state: MemberState,
    /// `None` only while invited.
    pub username: Option<String>,
    /// `None` only while invited.
    pub display_name: Option<String>,
    /// `None` uses the site default.
    pub locale: Option<String>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC.
    pub updated_at: PrimitiveDateTime,
    /// UTC; set exactly while deleted.
    pub deleted_at: Option<PrimitiveDateTime>,
    /// Oldest first.
    pub contact_addresses: Vec<ContactAddressView>,
}

impl MemberView {
    fn new(member: MemberEntity, addresses: Vec<ContactAddressEntity>) -> Self {
        Self {
            id: member.id,
            state: member.state,
            username: member.username,
            display_name: member.display_name,
            locale: member.locale,
            created_at: member.created_at,
            updated_at: member.updated_at,
            deleted_at: member.deleted_at,
            contact_addresses: addresses.into_iter().map(Into::into).collect(),
        }
    }
}

/// The member a guard is about.
fn target<P>(guard: &Guard<MemberObject, P>) -> MemberId {
    guard.subject().object.0
}

/// Now, in UTC.
pub(crate) fn now_utc() -> Result<PrimitiveDateTime, Error> {
    utc(SystemTime::now()).ok_or_else(|| Error::Io(anyhow!("the clock is out of range")))
}

/// When something deleted at `deleted_at` may be purged, in Unix ms.
pub(crate) fn purge_after_unix_ms(deleted_at: PrimitiveDateTime, config: &MembershipConfig) -> i64 {
    const DAY_MS: i64 = 86_400_000;
    unix_ms(deleted_at).saturating_add(i64::from(config.purge_after_days).saturating_mul(DAY_MS))
}

/// A taken username or address is the caller's mistake, not a database
/// failure.
pub(crate) fn conflict_is_invalid(error: sqlx::Error) -> Error {
    match &error {
        sqlx::Error::Database(db) if db.is_unique_violation() => Error::InvalidInput,
        _ => Error::Database(error),
    }
}

impl MemberService {
    /// The member with its addresses; `NotFound` if it doesn't exist.
    async fn view(&self, id: MemberId) -> Result<MemberView, Error> {
        let member = self
            .db
            .process(FindMember { id })
            .await?
            .ok_or(Error::NotFound)?;
        let addresses = self
            .db
            .process(ListContactAddresses { members: vec![id] })
            .await?;
        Ok(MemberView::new(member, addresses))
    }

    /// Why a guarded single-row update matched nothing: `NotFound` if the
    /// member doesn't exist, else `InvalidInput` (it is in the wrong state).
    async fn not_updated(&self, id: MemberId) -> Error {
        match self.db.process(FindMember { id }).await {
            Ok(Some(_)) => Error::InvalidInput,
            Ok(None) => Error::NotFound,
            Err(error) => error.into(),
        }
    }

    async fn updated(&self, id: MemberId) -> Result<MemberView, Error> {
        self.publisher
            .publish(MemberUpdated { member_id: id.0 })
            .await?;
        self.view(id).await
    }
}

/// What a new member starts as.
#[derive(Debug)]
pub enum MemberDraft {
    /// A member who can sign in once they have a credential (#30).
    Active {
        username: Proven<String, ValidUsername>,
        display_name: Proven<String, ValidDisplayName>,
        locale: Option<Proven<String, ValidLocale>>,
        /// The primary address, and whether it is already verified.
        email: Option<(EmailAddress, bool)>,
    },
    /// An invitation (#20): denied every check until [`ActivateMember`].
    /// Not exposed over RPC.
    Invited {
        username: Option<Proven<String, ValidUsername>>,
        display_name: Option<Proven<String, ValidDisplayName>>,
        /// Where the invitation goes; unverified.
        email: Option<EmailAddress>,
    },
}

/// Add a member. `InvalidInput` if the username is taken.
#[derive(Debug)]
pub struct CreateMember {
    pub guard: Guard<Organization, Allowed<WriteMembers, Organization>>,
    pub draft: MemberDraft,
}

struct NewMember {
    id: MemberId,
    state: MemberState,
    username: Option<String>,
    display_name: Option<String>,
    locale: Option<String>,
    email: Option<(EmailAddress, bool)>,
}

enum CreateMemberFlow {
    Start(NewMember),
    End(TxEnd<CreateMemberFlow>),
}

tx_effect! {
    enum CreateMemberEffect { write SubjectEntity, write MemberEntity, write ContactAddressEntity }
}

impl From<TxEnd<CreateMemberFlow>> for CreateMemberFlow {
    fn from(end: TxEnd<CreateMemberFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for CreateMemberFlow {
    type Capability = CreateMemberEffect;
    type Database = Postgres;
    type Commit = MemberView;
    type Abort = Error;
    type Report = AuthzReport;

    async fn step(mut tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let new = match state {
            Self::Start(new) => new,
            end @ Self::End(_) => return tx.end(end).await,
        };
        let subject = SubjectId(new.id.0);
        try_run!(
            tx,
            InsertSubject {
                id: subject,
                kind: SubjectKind::Member,
            }
        );
        let member = try_run!(
            tx,
            InsertMember {
                id: new.id,
                state: new.state,
                username: new.username,
                display_name: new.display_name,
                locale: new.locale,
            },
            conflict_is_invalid
        );
        let mut addresses = Vec::new();
        if let Some((address, verified)) = new.email {
            addresses.push(try_run!(
                tx,
                InsertContactAddress {
                    id: ContactAddressId::generate(),
                    member: new.id,
                    address,
                    verified,
                },
                conflict_is_invalid
            ));
        }
        tx.end(Self::End(TxEnd::Commit {
            output: MemberView::new(member, addresses),
            report: AuthzReport::subject(subject),
        }))
        .await
    }

    fn finished(self) -> Either<Self, TxEnd<Self>> {
        match self {
            Self::End(end) => Either::Right(end),
            state => Either::Left(state),
        }
    }
}

impl Processor<CreateMember> for MemberService {
    type Output = MemberView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: CreateMember) -> Result<MemberView, Error> {
        let id = MemberId::generate();
        let (new, invited) = match input.draft {
            MemberDraft::Active {
                username,
                display_name,
                locale,
                email,
            } => (
                NewMember {
                    id,
                    state: MemberState::Active,
                    username: Some(username.subject().clone()),
                    display_name: Some(display_name.subject().clone()),
                    locale: locale.map(|locale| locale.subject().clone()),
                    email,
                },
                false,
            ),
            MemberDraft::Invited {
                username,
                display_name,
                email,
            } => (
                NewMember {
                    id,
                    state: MemberState::Invited,
                    username: username.map(|name| name.subject().clone()),
                    display_name: display_name.map(|name| name.subject().clone()),
                    locale: None,
                    email: email.map(|address| (address, false)),
                },
                true,
            ),
        };
        let view = committed(
            self.db
                .process(Transaction(CreateMemberFlow::Start(new)))
                .await,
        )?;
        self.publisher
            .publish(MemberCreated {
                member_id: id.0,
                invited,
            })
            .await?;
        Ok(view)
    }
}

/// Make an invited member active with the names they picked. Unguarded:
/// only the enrolment path (#20, #23) calls it. `NotFound` for an unknown
/// member, `InvalidInput` if it isn't invited or the username is taken.
#[derive(Debug)]
pub struct ActivateMember {
    pub member: MemberId,
    pub username: Proven<String, ValidUsername>,
    pub display_name: Proven<String, ValidDisplayName>,
}

struct Activation {
    id: MemberId,
    username: String,
    display_name: String,
    at: PrimitiveDateTime,
}

enum ActivateMemberFlow {
    Start(Activation),
    End(TxEnd<ActivateMemberFlow>),
}

tx_effect! {
    enum ActivateMemberEffect { write MemberEntity }
}

impl From<TxEnd<ActivateMemberFlow>> for ActivateMemberFlow {
    fn from(end: TxEnd<ActivateMemberFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for ActivateMemberFlow {
    type Capability = ActivateMemberEffect;
    type Database = Postgres;
    type Commit = ();
    type Abort = Error;
    type Report = AuthzReport;

    async fn step(mut tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let activation = match state {
            Self::Start(activation) => activation,
            end @ Self::End(_) => return tx.end(end).await,
        };
        let id = activation.id;
        let Some(member) = try_run!(tx, LockMember { id }) else {
            bail!(tx, Error::NotFound);
        };
        if member.state != MemberState::Invited {
            bail!(tx, Error::InvalidInput);
        }
        let activated = try_run!(
            tx,
            ActivateInvitedMember {
                id,
                username: activation.username,
                display_name: activation.display_name,
                at: activation.at,
            },
            conflict_is_invalid
        );
        if activated.is_none() {
            bail!(tx, Error::InvalidInput);
        }
        tx.end(Self::End(TxEnd::Commit {
            output: (),
            report: AuthzReport::subject(SubjectId(id.0)),
        }))
        .await
    }

    fn finished(self) -> Either<Self, TxEnd<Self>> {
        match self {
            Self::End(end) => Either::Right(end),
            state => Either::Left(state),
        }
    }
}

impl Processor<ActivateMember> for MemberService {
    type Output = MemberView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ActivateMember) -> Result<MemberView, Error> {
        let activation = Activation {
            id: input.member,
            username: input.username.subject().clone(),
            display_name: input.display_name.subject().clone(),
            at: now_utc()?,
        };
        committed(
            self.db
                .process(Transaction(ActivateMemberFlow::Start(activation)))
                .await,
        )?;
        self.publisher
            .publish(MemberActivated {
                member_id: input.member.0,
            })
            .await?;
        self.view(input.member).await
    }
}

/// One member, to an identity admin or to the member itself. `NotFound` if
/// it doesn't exist.
#[derive(Debug)]
pub struct GetMember {
    pub guard: Guard<MemberObject, SelfOr<ReadMembers, MemberObject>>,
}

impl Processor<GetMember> for MemberService {
    type Output = MemberView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: GetMember) -> Result<MemberView, Error> {
        self.view(target(&input.guard)).await
    }
}

/// A page of members, newest first: optionally only those in `state`, and
/// optionally only those whose username starts with `query` or whose
/// display name contains it, ignoring case. An empty `query` matches all.
#[derive(Debug)]
pub struct ListMembers {
    pub guard: Guard<Organization, Allowed<ReadMembers, Organization>>,
    pub page: PageRequest,
    pub state: Option<MemberState>,
    pub query: Option<String>,
}

impl Processor<ListMembers> for MemberService {
    type Output = Page<MemberView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ListMembers) -> Result<Page<MemberView>, Error> {
        let rows = self
            .db
            .process(ListMemberRows {
                before: input.page.after.map(MemberId),
                state: input.state,
                query: input.query.filter(|query| !query.is_empty()),
                limit: input.page.limit(),
            })
            .await?;
        let page = Page::from_rows(&input.page, rows, |member| member.id.0);
        let mut addresses: HashMap<MemberId, Vec<ContactAddressEntity>> = HashMap::new();
        if !page.items.is_empty() {
            let members = page.items.iter().map(|member| member.id).collect();
            for address in self.db.process(ListContactAddresses { members }).await? {
                addresses
                    .entry(address.member_id)
                    .or_default()
                    .push(address);
            }
        }
        Ok(page.map(|member| {
            let own = addresses.remove(&member.id).unwrap_or_default();
            MemberView::new(member, own)
        }))
    }
}

/// Change a member's display name and locale; each `None` keeps the current
/// value, and `locale: Some(None)` resets it to the site default.
/// `NotFound` for an unknown member, `InvalidInput` if it is deleted.
#[derive(Debug)]
pub struct UpdateMemberProfile {
    pub guard: Guard<MemberObject, SelfOr<WriteMembers, MemberObject>>,
    pub display_name: Option<Proven<String, ValidDisplayName>>,
    pub locale: Option<Option<Proven<String, ValidLocale>>>,
}

impl Processor<UpdateMemberProfile> for MemberService {
    type Output = MemberView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: UpdateMemberProfile) -> Result<MemberView, Error> {
        let id = target(&input.guard);
        let updated = self
            .db
            .process(SetMemberProfile {
                id,
                display_name: input.display_name.map(|name| name.subject().clone()),
                set_locale: input.locale.is_some(),
                locale: input
                    .locale
                    .flatten()
                    .map(|locale| locale.subject().clone()),
                at: now_utc()?,
            })
            .await?;
        if updated.is_none() {
            return Err(self.not_updated(id).await);
        }
        self.updated(id).await
    }
}

/// Change a member's username. `NotFound` for an unknown member,
/// `InvalidInput` if it is invited or deleted, or the username is taken.
#[derive(Debug)]
pub struct ChangeMemberUsername {
    pub guard: Guard<MemberObject, SelfOr<ChangeUsername, MemberObject>>,
    pub username: Proven<String, ValidUsername>,
}

impl Processor<ChangeMemberUsername> for MemberService {
    type Output = MemberView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ChangeMemberUsername) -> Result<MemberView, Error> {
        let id = target(&input.guard);
        let updated = self
            .db
            .process(SetMemberUsername {
                id,
                username: input.username.subject().clone(),
                at: now_utc()?,
            })
            .await
            .map_err(conflict_is_invalid)?;
        if updated.is_none() {
            return Err(self.not_updated(id).await);
        }
        self.updated(id).await
    }
}

/// A lifecycle step of an existing member.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Transition {
    Suspend,
    Reinstate,
    Delete,
    Restore,
}

impl Transition {
    const fn allowed_from(self, state: MemberState) -> bool {
        matches!(
            (self, state),
            (Self::Suspend, MemberState::Active)
                | (Self::Reinstate, MemberState::Suspended)
                | (Self::Delete, MemberState::Active | MemberState::Suspended)
                | (Self::Restore, MemberState::Deleted)
        )
    }

    const fn to(self) -> MemberState {
        match self {
            Self::Suspend => MemberState::Suspended,
            Self::Reinstate | Self::Restore => MemberState::Active,
            Self::Delete => MemberState::Deleted,
        }
    }

    /// Whether the step can take root from its last active holder.
    const fn deactivates(self) -> bool {
        matches!(self, Self::Suspend | Self::Delete)
    }
}

struct StateChange {
    id: MemberId,
    transition: Transition,
    at: PrimitiveDateTime,
}

enum MemberStateFlow {
    Start(StateChange),
    End(TxEnd<MemberStateFlow>),
}

tx_effect! {
    enum MemberStateEffect { write MemberEntity, read OrganizationRoleGrantEntity }
}

impl From<TxEnd<MemberStateFlow>> for MemberStateFlow {
    fn from(end: TxEnd<MemberStateFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for MemberStateFlow {
    type Capability = MemberStateEffect;
    type Database = Postgres;
    type Commit = MemberEntity;
    type Abort = Error;
    type Report = AuthzReport;

    async fn step(mut tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let change = match state {
            Self::Start(change) => change,
            end @ Self::End(_) => return tx.end(end).await,
        };
        let id = change.id;
        if change.transition.deactivates() {
            try_run!(tx, AdvisoryXactLock(ROOT_HOLDERS_LOCK));
        }
        let Some(member) = try_run!(tx, LockMember { id }) else {
            bail!(tx, Error::NotFound);
        };
        if !change.transition.allowed_from(member.state) {
            bail!(tx, Error::InvalidInput);
        }
        if change.transition.deactivates() && member.state == MemberState::Active {
            let holds_root = try_run!(tx, MemberRootGrants { id }) > 0;
            if holds_root && try_run!(tx, OtherActiveRootHolders { except: id }) == 0 {
                bail!(tx, Error::InvalidInput);
            }
        }
        let to = change.transition.to();
        let member = try_run!(
            tx,
            SetMemberState {
                id,
                state: to,
                deleted_at: (to == MemberState::Deleted).then_some(change.at),
                at: change.at,
            }
        );
        tx.end(Self::End(TxEnd::Commit {
            output: member,
            report: AuthzReport::subject(SubjectId(id.0)),
        }))
        .await
    }

    fn finished(self) -> Either<Self, TxEnd<Self>> {
        match self {
            Self::End(end) => Either::Right(end),
            state => Either::Left(state),
        }
    }
}

impl MemberService {
    /// Run `transition` on the member; `NotFound` for an unknown member,
    /// `InvalidInput` from the wrong state or for the last active root
    /// holder.
    async fn transition(&self, id: MemberId, transition: Transition) -> Result<MemberView, Error> {
        let change = StateChange {
            id,
            transition,
            at: now_utc()?,
        };
        let member = committed(
            self.db
                .process(Transaction(MemberStateFlow::Start(change)))
                .await,
        )?;
        let member_id = id.0;
        match transition {
            Transition::Suspend => {
                self.publisher
                    .publish(MemberSuspended { member_id })
                    .await?
            }
            Transition::Reinstate => {
                self.publisher
                    .publish(MemberReinstated { member_id })
                    .await?;
            }
            Transition::Delete => {
                let config = self
                    .config
                    .process(LoadConfig::<MembershipConfig>::new())
                    .await?;
                let deleted_at = member.deleted_at.unwrap_or(member.updated_at);
                self.publisher
                    .publish(MemberDeleted {
                        member_id,
                        purge_after_unix_ms: purge_after_unix_ms(deleted_at, &config),
                    })
                    .await?;
            }
            Transition::Restore => self.publisher.publish(MemberRestored { member_id }).await?,
        }
        let addresses = self
            .db
            .process(ListContactAddresses { members: vec![id] })
            .await?;
        Ok(MemberView::new(member, addresses))
    }
}

/// Suspend an active member: every check is denied until it is reinstated.
#[derive(Debug)]
pub struct SuspendMember {
    pub guard: Guard<MemberObject, Allowed<WriteMembers, MemberObject>>,
}

impl Processor<SuspendMember> for MemberService {
    type Output = MemberView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: SuspendMember) -> Result<MemberView, Error> {
        self.transition(target(&input.guard), Transition::Suspend)
            .await
    }
}

/// Make a suspended member active again.
#[derive(Debug)]
pub struct ReinstateMember {
    pub guard: Guard<MemberObject, Allowed<WriteMembers, MemberObject>>,
}

impl Processor<ReinstateMember> for MemberService {
    type Output = MemberView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ReinstateMember) -> Result<MemberView, Error> {
        self.transition(target(&input.guard), Transition::Reinstate)
            .await
    }
}

/// Delete an active or suspended member: a tombstone that keeps everything
/// until the purge job removes it after `purge_after_days`. An invited
/// member is `InvalidInput`: revoke the invitation instead.
#[derive(Debug)]
pub struct DeleteMember {
    pub guard: Guard<MemberObject, Allowed<WriteMembers, MemberObject>>,
}

impl Processor<DeleteMember> for MemberService {
    type Output = MemberView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: DeleteMember) -> Result<MemberView, Error> {
        self.transition(target(&input.guard), Transition::Delete)
            .await
    }
}

/// Bring a deleted member back, active, with everything it kept.
#[derive(Debug)]
pub struct RestoreMember {
    pub guard: Guard<MemberObject, Allowed<WriteMembers, MemberObject>>,
}

impl Processor<RestoreMember> for MemberService {
    type Output = MemberView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: RestoreMember) -> Result<MemberView, Error> {
        self.transition(target(&input.guard), Transition::Restore)
            .await
    }
}

/// Withdraw an invitation: the invited member is deleted for good.
/// `NotFound` for an unknown member, `InvalidInput` if it isn't invited.
#[derive(Debug)]
pub struct RevokeInvitation {
    pub guard: Guard<MemberObject, Allowed<WriteMembers, MemberObject>>,
}

enum RevokeInvitationFlow {
    Start(MemberId),
    End(TxEnd<RevokeInvitationFlow>),
}

tx_effect! {
    enum RevokeInvitationEffect { write SubjectEntity, write MemberEntity }
}

impl From<TxEnd<RevokeInvitationFlow>> for RevokeInvitationFlow {
    fn from(end: TxEnd<RevokeInvitationFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for RevokeInvitationFlow {
    type Capability = RevokeInvitationEffect;
    type Database = Postgres;
    type Commit = ();
    type Abort = Error;
    type Report = AuthzReport;

    async fn step(mut tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let id = match state {
            Self::Start(id) => id,
            end @ Self::End(_) => return tx.end(end).await,
        };
        let Some(member) = try_run!(tx, LockMember { id }) else {
            bail!(tx, Error::NotFound);
        };
        if member.state != MemberState::Invited {
            bail!(tx, Error::InvalidInput);
        }
        let subject = SubjectId(id.0);
        try_run!(tx, DeleteSubject { id: subject });
        tx.end(Self::End(TxEnd::Commit {
            output: (),
            report: AuthzReport::subject(subject),
        }))
        .await
    }

    fn finished(self) -> Either<Self, TxEnd<Self>> {
        match self {
            Self::End(end) => Either::Right(end),
            state => Either::Left(state),
        }
    }
}

impl Processor<RevokeInvitation> for MemberService {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: RevokeInvitation) -> Result<(), Error> {
        let id = target(&input.guard);
        committed(
            self.db
                .process(Transaction(RevokeInvitationFlow::Start(id)))
                .await,
        )?;
        self.publisher
            .publish(MemberPurged { member_id: id.0 })
            .await?;
        Ok(())
    }
}

/// Add an address to a member; it becomes primary if the member has none.
/// Only an identity admin may add it as `verified` (`PermissionsDenied`
/// for the member itself). `NotFound` for an unknown member,
/// `InvalidInput` if the member has the address already, or it is verified
/// for another member.
#[derive(Debug)]
pub struct AddContactAddress {
    pub guard: Guard<MemberObject, SelfOr<WriteMembers, MemberObject>>,
    pub address: EmailAddress,
    pub verified: bool,
}

impl Processor<AddContactAddress> for MemberService {
    type Output = MemberView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: AddContactAddress) -> Result<MemberView, Error> {
        if input.verified && !via_permission(&input.guard) {
            return Err(Error::PermissionsDenied);
        }
        let id = target(&input.guard);
        self.db
            .process(InsertContactAddress {
                id: ContactAddressId::generate(),
                member: id,
                address: input.address,
                verified: input.verified,
            })
            .await
            .map_err(|error| match &error {
                sqlx::Error::Database(db) if db.is_foreign_key_violation() => Error::NotFound,
                _ => conflict_is_invalid(error),
            })?;
        self.updated(id).await
    }
}

/// Remove an address of a member. `NotFound` if the member has no such
/// address.
#[derive(Debug)]
pub struct RemoveContactAddress {
    pub guard: Guard<MemberObject, SelfOr<WriteMembers, MemberObject>>,
    pub address: ContactAddressId,
}

impl Processor<RemoveContactAddress> for MemberService {
    type Output = MemberView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: RemoveContactAddress) -> Result<MemberView, Error> {
        let id = target(&input.guard);
        let removed = self
            .db
            .process(DeleteContactAddress {
                member: id,
                id: input.address,
            })
            .await?;
        if removed == 0 {
            return Err(Error::NotFound);
        }
        self.updated(id).await
    }
}

/// Make an address of a member its primary one. `NotFound` if the member has
/// no such address.
#[derive(Debug)]
pub struct SetPrimaryContactAddress {
    pub guard: Guard<MemberObject, SelfOr<WriteMembers, MemberObject>>,
    pub address: ContactAddressId,
}

enum SetPrimaryFlow {
    Start(MemberId, ContactAddressId),
    End(TxEnd<SetPrimaryFlow>),
}

tx_effect! {
    enum SetPrimaryEffect { write ContactAddressEntity }
}

impl From<TxEnd<SetPrimaryFlow>> for SetPrimaryFlow {
    fn from(end: TxEnd<SetPrimaryFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for SetPrimaryFlow {
    type Capability = SetPrimaryEffect;
    type Database = Postgres;
    type Commit = ();
    type Abort = Error;
    type Report = AuthzReport;

    async fn step(mut tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let (member, id) = match state {
            Self::Start(member, id) => (member, id),
            end @ Self::End(_) => return tx.end(end).await,
        };
        try_run!(tx, ClearPrimaryContactAddress { member });
        if try_run!(tx, MarkPrimaryContactAddress { member, id }) == 0 {
            bail!(tx, Error::NotFound);
        }
        tx.end(Self::End(TxEnd::Commit {
            output: (),
            report: AuthzReport::default(),
        }))
        .await
    }

    fn finished(self) -> Either<Self, TxEnd<Self>> {
        match self {
            Self::End(end) => Either::Right(end),
            state => Either::Left(state),
        }
    }
}

impl Processor<SetPrimaryContactAddress> for MemberService {
    type Output = MemberView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: SetPrimaryContactAddress) -> Result<MemberView, Error> {
        let id = target(&input.guard);
        committed(
            self.db
                .process(Transaction(SetPrimaryFlow::Start(id, input.address)))
                .await,
        )?;
        self.updated(id).await
    }
}

/// Choose the address a member receives notices on, or clear the choice
/// with `None` so notices go to every verified address. `NotFound` if the
/// member has no such address, `InvalidInput` if it isn't verified.
#[derive(Debug)]
pub struct SetNotificationContactAddress {
    pub guard: Guard<MemberObject, SelfOr<WriteMembers, MemberObject>>,
    pub address: Option<ContactAddressId>,
}

enum SetNotificationFlow {
    Start(MemberId, Option<ContactAddressId>),
    End(TxEnd<SetNotificationFlow>),
}

tx_effect! {
    enum SetNotificationEffect { write ContactAddressEntity }
}

impl From<TxEnd<SetNotificationFlow>> for SetNotificationFlow {
    fn from(end: TxEnd<SetNotificationFlow>) -> Self {
        Self::End(end)
    }
}

/// Marking an unverified address breaks `contact_address_notification_verified`:
/// the caller's mistake.
fn unverified_is_invalid(error: sqlx::Error) -> Error {
    match &error {
        sqlx::Error::Database(db) if db.is_check_violation() => Error::InvalidInput,
        _ => Error::Database(error),
    }
}

impl TxFlow for SetNotificationFlow {
    type Capability = SetNotificationEffect;
    type Database = Postgres;
    type Commit = ();
    type Abort = Error;
    type Report = AuthzReport;

    async fn step(mut tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let (member, address) = match state {
            Self::Start(member, address) => (member, address),
            end @ Self::End(_) => return tx.end(end).await,
        };
        try_run!(tx, ClearNotificationContactAddress { member });
        if let Some(id) = address
            && try_run!(
                tx,
                MarkNotificationContactAddress { member, id },
                unverified_is_invalid
            ) == 0
        {
            bail!(tx, Error::NotFound);
        }
        tx.end(Self::End(TxEnd::Commit {
            output: (),
            report: AuthzReport::default(),
        }))
        .await
    }

    fn finished(self) -> Either<Self, TxEnd<Self>> {
        match self {
            Self::End(end) => Either::Right(end),
            state => Either::Left(state),
        }
    }
}

impl Processor<SetNotificationContactAddress> for MemberService {
    type Output = MemberView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: SetNotificationContactAddress) -> Result<MemberView, Error> {
        let id = target(&input.guard);
        committed(
            self.db
                .process(Transaction(SetNotificationFlow::Start(id, input.address)))
                .await,
        )?;
        self.updated(id).await
    }
}

/// Mark an address verified. Unguarded: only the verification path (#27)
/// calls it. `NotFound` if the member has no such address, `InvalidInput`
/// if it is verified for another member.
#[derive(Debug, Clone, Copy)]
pub struct MarkContactAddressVerified {
    pub member: MemberId,
    pub address: ContactAddressId,
}

impl Processor<MarkContactAddressVerified> for MemberService {
    type Output = MemberView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: MarkContactAddressVerified) -> Result<MemberView, Error> {
        let marked = self
            .db
            .process(SetContactAddressVerified {
                member: input.member,
                id: input.address,
            })
            .await
            .map_err(conflict_is_invalid)?;
        if marked == 0 {
            return Err(Error::NotFound);
        }
        self.updated(input.member).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transitions_follow_the_state_machine() {
        use MemberState::{Active, Deleted, Invited, Suspended};
        let allowed = |transition: Transition| {
            [Invited, Active, Suspended, Deleted]
                .into_iter()
                .filter(|state| transition.allowed_from(*state))
                .collect::<Vec<_>>()
        };
        assert_eq!(allowed(Transition::Suspend), [Active]);
        assert_eq!(allowed(Transition::Reinstate), [Suspended]);
        assert_eq!(allowed(Transition::Delete), [Active, Suspended]);
        assert_eq!(allowed(Transition::Restore), [Deleted]);
    }

    #[test]
    fn purge_is_the_configured_days_after_deletion() {
        let epoch = time::OffsetDateTime::UNIX_EPOCH;
        let deleted_at = PrimitiveDateTime::new(epoch.date(), epoch.time());
        let config = MembershipConfig {
            purge_after_days: 2,
        };
        assert_eq!(purge_after_unix_ms(deleted_at, &config), 172_800_000);
    }
}
