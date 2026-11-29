//! `ServiceAccountService`: service accounts and their lifecycle.
//!
//! A service account is a subject that isn't a member: a machine under
//! `/b/{username}`, with the member username and display-name rules. It is
//! `active`, `suspended`, or `deleted` (a restorable tombstone the purge job
//! removes later). Every transition is a transaction flow that reports the
//! service account, so the permission cache forgets it at once. Only
//! identity admins manage service accounts: there is no acting on oneself.

use crate::config::MembershipConfig;
use crate::entities::db::service_account::{
    FindServiceAccount, InsertServiceAccount, ListServiceAccounts as ListServiceAccountRows,
    LockServiceAccount, ServiceAccountEntity, SetServiceAccountDisplayName, SetServiceAccountState,
    SetServiceAccountUsername,
};
use crate::entities::db::subject::{InsertSubject, SubjectEntity, SubjectId, SubjectKind};
use crate::events::service_account::{
    ServiceAccountCreated, ServiceAccountDeleted, ServiceAccountReinstated, ServiceAccountRestored,
    ServiceAccountSuspended, ServiceAccountUpdated,
};
use crate::permissions::{ReadServiceAccounts, WriteServiceAccounts};
use crate::services::access::{Allowed, Guard, ServiceAccountObject};
use crate::services::authz_cache::{AuthzReport, MembershipDb, committed};
use crate::services::member::{bail, conflict_is_invalid, now_utc, purge_after_unix_ms, try_run};
use crate::services::page::{Page, PageRequest};
use crate::services::resolver::PermissionResolver;
use crate::utils::text::{ValidDisplayName, ValidUsername};
use base::Error;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use rebac::Organization;
use sqlx::Postgres;
use time::PrimitiveDateTime;
use wakuwaku::entity::sqlx::transaction::{Either, Transaction, Tx, TxEnd, TxFlow, TxState};
use wakuwaku::entity::tx_effect;
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::Proven;

pub use crate::entities::db::service_account::{ServiceAccountId, ServiceAccountState};

/// Creates service accounts, renames them and moves them through their
/// lifecycle.
#[derive(Clone)]
pub struct ServiceAccountService {
    db: MembershipDb,
    publisher: Publisher,
    resolver: PermissionResolver,
    config: ConfigLoader,
}

impl ServiceAccountService {
    /// `config` gives the purge delay announced by [`ServiceAccountDeleted`].
    pub const fn new(
        db: MembershipDb,
        publisher: Publisher,
        resolver: PermissionResolver,
        config: ConfigLoader,
    ) -> Self {
        Self {
            db,
            publisher,
            resolver,
            config,
        }
    }

    /// The resolver the guards of this service are proven with.
    pub const fn resolver(&self) -> &PermissionResolver {
        &self.resolver
    }
}

/// A service account, as the directory shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceAccountView {
    pub id: ServiceAccountId,
    pub state: ServiceAccountState,
    pub username: String,
    pub display_name: String,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC.
    pub updated_at: PrimitiveDateTime,
    /// UTC; set exactly while deleted.
    pub deleted_at: Option<PrimitiveDateTime>,
}

impl From<ServiceAccountEntity> for ServiceAccountView {
    fn from(row: ServiceAccountEntity) -> Self {
        Self {
            id: row.id,
            state: row.state,
            username: row.username,
            display_name: row.display_name,
            created_at: row.created_at,
            updated_at: row.updated_at,
            deleted_at: row.deleted_at,
        }
    }
}

/// The service account a guard is about.
fn target<P>(guard: &Guard<ServiceAccountObject, P>) -> ServiceAccountId {
    guard.subject().object.0
}

impl ServiceAccountService {
    /// Why a guarded single-row update matched nothing: `NotFound` if the
    /// service account doesn't exist, else `InvalidInput` (it is deleted).
    async fn not_updated(&self, id: ServiceAccountId) -> Error {
        match self.db.process(FindServiceAccount { id }).await {
            Ok(Some(_)) => Error::InvalidInput,
            Ok(None) => Error::NotFound,
            Err(error) => error.into(),
        }
    }

    async fn updated(
        &self,
        row: Option<ServiceAccountEntity>,
        id: ServiceAccountId,
    ) -> Result<ServiceAccountView, Error> {
        let Some(row) = row else {
            return Err(self.not_updated(id).await);
        };
        self.publisher
            .publish(ServiceAccountUpdated {
                service_account_id: id.0,
            })
            .await?;
        Ok(row.into())
    }
}

/// Add an active service account. `InvalidInput` if the username is taken.
#[derive(Debug)]
pub struct CreateServiceAccount {
    pub guard: Guard<Organization, Allowed<WriteServiceAccounts, Organization>>,
    pub username: Proven<String, ValidUsername>,
    pub display_name: Proven<String, ValidDisplayName>,
}

struct NewServiceAccount {
    id: ServiceAccountId,
    username: String,
    display_name: String,
}

enum CreateServiceAccountFlow {
    Start(NewServiceAccount),
    End(TxEnd<CreateServiceAccountFlow>),
}

tx_effect! {
    enum CreateServiceAccountEffect { write SubjectEntity, write ServiceAccountEntity }
}

impl From<TxEnd<CreateServiceAccountFlow>> for CreateServiceAccountFlow {
    fn from(end: TxEnd<CreateServiceAccountFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for CreateServiceAccountFlow {
    type Capability = CreateServiceAccountEffect;
    type Database = Postgres;
    type Commit = ServiceAccountEntity;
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
                kind: SubjectKind::ServiceAccount,
            }
        );
        let row = try_run!(
            tx,
            InsertServiceAccount {
                id: new.id,
                username: new.username,
                display_name: new.display_name,
            },
            conflict_is_invalid
        );
        tx.end(Self::End(TxEnd::Commit {
            output: row,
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

impl Processor<CreateServiceAccount> for ServiceAccountService {
    type Output = ServiceAccountView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: CreateServiceAccount) -> Result<ServiceAccountView, Error> {
        let id = ServiceAccountId::generate();
        let new = NewServiceAccount {
            id,
            username: input.username.subject().clone(),
            display_name: input.display_name.subject().clone(),
        };
        let row = committed(
            self.db
                .process(Transaction(CreateServiceAccountFlow::Start(new)))
                .await,
        )?;
        self.publisher
            .publish(ServiceAccountCreated {
                service_account_id: id.0,
            })
            .await?;
        Ok(row.into())
    }
}

/// One service account. `NotFound` if it doesn't exist.
#[derive(Debug)]
pub struct GetServiceAccount {
    pub guard: Guard<ServiceAccountObject, Allowed<ReadServiceAccounts, ServiceAccountObject>>,
}

impl Processor<GetServiceAccount> for ServiceAccountService {
    type Output = ServiceAccountView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: GetServiceAccount) -> Result<ServiceAccountView, Error> {
        self.db
            .process(FindServiceAccount {
                id: target(&input.guard),
            })
            .await?
            .map(Into::into)
            .ok_or(Error::NotFound)
    }
}

/// A page of service accounts, newest first, filtered like
/// [`ListMembers`](crate::services::member::ListMembers).
#[derive(Debug)]
pub struct ListServiceAccounts {
    pub guard: Guard<Organization, Allowed<ReadServiceAccounts, Organization>>,
    pub page: PageRequest,
    pub state: Option<ServiceAccountState>,
    pub query: Option<String>,
}

impl Processor<ListServiceAccounts> for ServiceAccountService {
    type Output = Page<ServiceAccountView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ListServiceAccounts) -> Result<Page<ServiceAccountView>, Error> {
        let rows = self
            .db
            .process(ListServiceAccountRows {
                before: input.page.after.map(ServiceAccountId),
                state: input.state,
                query: input.query.filter(|query| !query.is_empty()),
                limit: input.page.limit(),
            })
            .await?;
        Ok(Page::from_rows(&input.page, rows, |row| row.id.0).map(Into::into))
    }
}

/// Change a service account's display name. `NotFound` for an unknown
/// service account, `InvalidInput` if it is deleted.
#[derive(Debug)]
pub struct UpdateServiceAccount {
    pub guard: Guard<ServiceAccountObject, Allowed<WriteServiceAccounts, ServiceAccountObject>>,
    pub display_name: Proven<String, ValidDisplayName>,
}

impl Processor<UpdateServiceAccount> for ServiceAccountService {
    type Output = ServiceAccountView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: UpdateServiceAccount) -> Result<ServiceAccountView, Error> {
        let id = target(&input.guard);
        let row = self
            .db
            .process(SetServiceAccountDisplayName {
                id,
                display_name: input.display_name.subject().clone(),
                at: now_utc()?,
            })
            .await?;
        self.updated(row, id).await
    }
}

/// Change a service account's username. `NotFound` for an unknown service
/// account, `InvalidInput` if it is deleted or the username is taken.
#[derive(Debug)]
pub struct ChangeServiceAccountUsername {
    pub guard: Guard<ServiceAccountObject, Allowed<WriteServiceAccounts, ServiceAccountObject>>,
    pub username: Proven<String, ValidUsername>,
}

impl Processor<ChangeServiceAccountUsername> for ServiceAccountService {
    type Output = ServiceAccountView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(
        &self,
        input: ChangeServiceAccountUsername,
    ) -> Result<ServiceAccountView, Error> {
        let id = target(&input.guard);
        let row = self
            .db
            .process(SetServiceAccountUsername {
                id,
                username: input.username.subject().clone(),
                at: now_utc()?,
            })
            .await
            .map_err(conflict_is_invalid)?;
        self.updated(row, id).await
    }
}

/// A lifecycle step of an existing service account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Transition {
    Suspend,
    Reinstate,
    Delete,
    Restore,
}

impl Transition {
    const fn allowed_from(self, state: ServiceAccountState) -> bool {
        matches!(
            (self, state),
            (Self::Suspend, ServiceAccountState::Active)
                | (Self::Reinstate, ServiceAccountState::Suspended)
                | (
                    Self::Delete,
                    ServiceAccountState::Active | ServiceAccountState::Suspended
                )
                | (Self::Restore, ServiceAccountState::Deleted)
        )
    }

    const fn to(self) -> ServiceAccountState {
        match self {
            Self::Suspend => ServiceAccountState::Suspended,
            Self::Reinstate | Self::Restore => ServiceAccountState::Active,
            Self::Delete => ServiceAccountState::Deleted,
        }
    }
}

struct StateChange {
    id: ServiceAccountId,
    transition: Transition,
    at: PrimitiveDateTime,
}

enum ServiceAccountStateFlow {
    Start(StateChange),
    End(TxEnd<ServiceAccountStateFlow>),
}

tx_effect! {
    enum ServiceAccountStateEffect { write ServiceAccountEntity }
}

impl From<TxEnd<ServiceAccountStateFlow>> for ServiceAccountStateFlow {
    fn from(end: TxEnd<ServiceAccountStateFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for ServiceAccountStateFlow {
    type Capability = ServiceAccountStateEffect;
    type Database = Postgres;
    type Commit = ServiceAccountEntity;
    type Abort = Error;
    type Report = AuthzReport;

    async fn step(mut tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let change = match state {
            Self::Start(change) => change,
            end @ Self::End(_) => return tx.end(end).await,
        };
        let id = change.id;
        let Some(row) = try_run!(tx, LockServiceAccount { id }) else {
            bail!(tx, Error::NotFound);
        };
        if !change.transition.allowed_from(row.state) {
            bail!(tx, Error::InvalidInput);
        }
        let to = change.transition.to();
        let row = try_run!(
            tx,
            SetServiceAccountState {
                id,
                state: to,
                deleted_at: (to == ServiceAccountState::Deleted).then_some(change.at),
                at: change.at,
            }
        );
        tx.end(Self::End(TxEnd::Commit {
            output: row,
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

impl ServiceAccountService {
    /// Run `transition` on the service account; `NotFound` if it doesn't
    /// exist, `InvalidInput` from the wrong state.
    async fn transition(
        &self,
        id: ServiceAccountId,
        transition: Transition,
    ) -> Result<ServiceAccountView, Error> {
        let change = StateChange {
            id,
            transition,
            at: now_utc()?,
        };
        let row = committed(
            self.db
                .process(Transaction(ServiceAccountStateFlow::Start(change)))
                .await,
        )?;
        let service_account_id = id.0;
        match transition {
            Transition::Suspend => {
                self.publisher
                    .publish(ServiceAccountSuspended { service_account_id })
                    .await?;
            }
            Transition::Reinstate => {
                self.publisher
                    .publish(ServiceAccountReinstated { service_account_id })
                    .await?;
            }
            Transition::Delete => {
                let config = self
                    .config
                    .process(LoadConfig::<MembershipConfig>::new())
                    .await?;
                let deleted_at = row.deleted_at.unwrap_or(row.updated_at);
                self.publisher
                    .publish(ServiceAccountDeleted {
                        service_account_id,
                        purge_after_unix_ms: purge_after_unix_ms(deleted_at, &config),
                    })
                    .await?;
            }
            Transition::Restore => {
                self.publisher
                    .publish(ServiceAccountRestored { service_account_id })
                    .await?;
            }
        }
        Ok(row.into())
    }
}

/// Suspend an active service account: every check is denied until it is
/// reinstated.
#[derive(Debug)]
pub struct SuspendServiceAccount {
    pub guard: Guard<ServiceAccountObject, Allowed<WriteServiceAccounts, ServiceAccountObject>>,
}

impl Processor<SuspendServiceAccount> for ServiceAccountService {
    type Output = ServiceAccountView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: SuspendServiceAccount) -> Result<ServiceAccountView, Error> {
        self.transition(target(&input.guard), Transition::Suspend)
            .await
    }
}

/// Make a suspended service account active again.
#[derive(Debug)]
pub struct ReinstateServiceAccount {
    pub guard: Guard<ServiceAccountObject, Allowed<WriteServiceAccounts, ServiceAccountObject>>,
}

impl Processor<ReinstateServiceAccount> for ServiceAccountService {
    type Output = ServiceAccountView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ReinstateServiceAccount) -> Result<ServiceAccountView, Error> {
        self.transition(target(&input.guard), Transition::Reinstate)
            .await
    }
}

/// Delete an active or suspended service account: a tombstone that keeps
/// everything until the purge job removes it after `purge_after_days`.
#[derive(Debug)]
pub struct DeleteServiceAccount {
    pub guard: Guard<ServiceAccountObject, Allowed<WriteServiceAccounts, ServiceAccountObject>>,
}

impl Processor<DeleteServiceAccount> for ServiceAccountService {
    type Output = ServiceAccountView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: DeleteServiceAccount) -> Result<ServiceAccountView, Error> {
        self.transition(target(&input.guard), Transition::Delete)
            .await
    }
}

/// Bring a deleted service account back, active, with everything it kept.
#[derive(Debug)]
pub struct RestoreServiceAccount {
    pub guard: Guard<ServiceAccountObject, Allowed<WriteServiceAccounts, ServiceAccountObject>>,
}

impl Processor<RestoreServiceAccount> for ServiceAccountService {
    type Output = ServiceAccountView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: RestoreServiceAccount) -> Result<ServiceAccountView, Error> {
        self.transition(target(&input.guard), Transition::Restore)
            .await
    }
}
