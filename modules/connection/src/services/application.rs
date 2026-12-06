//! `ApplicationService`: the registry of applications and their OIDC
//! clients.
//!
//! An application is created with its OIDC client, its first client secret
//! (confidential clients only) and its access rule in `membership`, which
//! admits only the caller who created it until someone changes it. The
//! rule is not in the application's transaction: it is created first and
//! deleted again if the application can't be stored, and deleting an
//! application deletes its rule first, so an application never exists
//! without a rule that admits nobody.

use crate::config::ApplicationConnectionConfig;
use crate::entities::db::application::{
    ApplicationEntity, ApplicationId, DeleteApplication as DeleteApplicationRow, FindApplication,
    InsertApplication, ListApplications as ListApplicationRows,
    UpdateApplication as UpdateApplicationRow,
};
use crate::entities::db::client_secret::{
    ClientSecretEntity, ClientSecretsOf, InsertClientSecret, is_live,
};
use crate::entities::db::oidc_client::{
    ClientType, FindOidcClient, InsertOidcClient, OidcClientEntity, OidcClientsOf, UpdateOidcClient,
};
use crate::events::application::{ApplicationCreated, ApplicationDeleted, ApplicationUpdated};
use crate::permissions::{ReadApplications, WriteApplications};
use crate::services::oidc_metadata::{ProviderEndpoints, provider_endpoints};
use crate::services::spec::{ApplicationSpec, CheckedSpec, check_spec};
use crate::services::{application_resource, bail, now_utc, try_run};
use crate::utils::token::{self, CLIENT_SECRET_PREFIX, TokenHash};
use base::Error;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use membership::services::access::{Allowed, Guard};
use membership::services::access_rule::{
    CreateAccessRule, DeleteAccessRule, ResourceAccessService,
};
use membership::services::authz_cache::committed;
use rebac::Organization;
use sqlx::Postgres;
use std::collections::HashMap;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::sqlx::transaction::{Either, Transaction, Tx, TxEnd, TxFlow, TxState};
use wakuwaku::entity::{Db, ReadWrite, tx_effect};
use wakuwaku::iggy::Publisher;

/// The caller may read every application.
pub type ReadApplicationsGuard = Guard<Organization, Allowed<ReadApplications, Organization>>;
/// The caller may change every application.
pub type WriteApplicationsGuard = Guard<Organization, Allowed<WriteApplications, Organization>>;

/// Registers, reads, changes and deletes applications.
#[derive(Clone)]
pub struct ApplicationService {
    db: Db<PgSource, ReadWrite>,
    publisher: Publisher,
    config: ConfigLoader,
    access: ResourceAccessService,
}

impl ApplicationService {
    pub const fn new(
        db: Db<PgSource, ReadWrite>,
        publisher: Publisher,
        config: ConfigLoader,
        access: ResourceAccessService,
    ) -> Self {
        Self {
            db,
            publisher,
            config,
            access,
        }
    }
}

/// An application with its OIDC client.
#[derive(Debug, Clone)]
pub struct ApplicationView {
    pub application: ApplicationEntity,
    pub client: OidcClientEntity,
    /// The client's unexpired secrets, newest first; empty in lists.
    pub secrets: Vec<ClientSecretEntity>,
}

/// An application just registered, and its first client secret
/// (confidential clients only). The secret is shown only here.
#[derive(Debug)]
pub struct CreatedApplication {
    pub application: ApplicationView,
    pub client_secret: Option<String>,
}

/// Register an application with an OIDC client of `client_type`, and an
/// access rule admitting only the caller. `InvalidInput` if `spec` breaks a
/// rule of [`check_spec`].
pub struct CreateApplication {
    pub guard: WriteApplicationsGuard,
    pub client_type: ClientType,
    pub spec: ApplicationSpec,
}

/// One application. `NotFound` if it doesn't exist.
pub struct GetApplication {
    pub guard: ReadApplicationsGuard,
    pub id: ApplicationId,
}

/// Every application, oldest first, without secrets.
pub struct ListApplications {
    pub guard: ReadApplicationsGuard,
}

/// Where relying parties find this provider: its issuer and endpoints.
pub struct GetProviderInfo {
    pub guard: ReadApplicationsGuard,
}

/// Replace an application's settings; its client type stays.
/// `InvalidInput` if `spec` breaks a rule of [`check_spec`]; `NotFound` if
/// it doesn't exist.
pub struct UpdateApplication {
    pub guard: WriteApplicationsGuard,
    pub id: ApplicationId,
    pub spec: ApplicationSpec,
}

/// Delete an application with its OIDC client, secrets and access rule.
/// `NotFound` if it doesn't exist.
pub struct DeleteApplication {
    pub guard: WriteApplicationsGuard,
    pub id: ApplicationId,
}

impl ApplicationService {
    async fn checked(
        &self,
        spec: ApplicationSpec,
        client_type: ClientType,
    ) -> Result<CheckedSpec, Error> {
        let config = self
            .config
            .process(LoadConfig::<ApplicationConnectionConfig>::new())
            .await?;
        check_spec(spec, client_type, config.max_token_lifetime_secs)
    }

    /// The unexpired secrets of application `id`, newest first.
    async fn live_secrets(
        &self,
        id: ApplicationId,
        now: PrimitiveDateTime,
    ) -> Result<Vec<ClientSecretEntity>, Error> {
        let mut secrets = self
            .db
            .process(ClientSecretsOf { application_id: id })
            .await?;
        secrets.retain(|secret| is_live(secret.expires_at, now));
        Ok(secrets)
    }
}

/// What a new application's transaction stores.
struct NewApplication {
    id: ApplicationId,
    client_type: ClientType,
    spec: CheckedSpec,
    secret_hash: Option<TokenHash>,
    now: PrimitiveDateTime,
}

enum CreateApplicationFlow {
    Start(NewApplication),
    End(TxEnd<CreateApplicationFlow>),
}

tx_effect! {
    enum CreateApplicationEffect {
        write ApplicationEntity,
        write OidcClientEntity,
        write ClientSecretEntity,
    }
}

impl From<TxEnd<CreateApplicationFlow>> for CreateApplicationFlow {
    fn from(end: TxEnd<CreateApplicationFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for CreateApplicationFlow {
    type Capability = CreateApplicationEffect;
    type Database = Postgres;
    type Commit = ApplicationView;
    type Abort = Error;
    type Report = ();

    async fn step(mut tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let new = match state {
            Self::Start(new) => new,
            end @ Self::End(_) => return tx.end(end).await,
        };
        let spec = new.spec;
        let application = try_run!(
            tx,
            InsertApplication {
                id: new.id,
                name: spec.name,
                icon_url: spec.icon_url,
                launch_url: spec.launch_url,
                now: new.now,
            }
        );
        let client = try_run!(
            tx,
            InsertOidcClient {
                client: OidcClientEntity {
                    application_id: new.id,
                    client_type: new.client_type,
                    redirect_uris: spec.redirect_uris,
                    post_logout_redirect_uris: spec.post_logout_redirect_uris,
                    allowed_scopes: spec.allowed_scopes,
                    access_token_lifetime_secs: spec.access_token_lifetime_secs,
                    id_token_lifetime_secs: spec.id_token_lifetime_secs,
                    refresh_token_lifetime_secs: spec.refresh_token_lifetime_secs,
                    consent_policy: spec.consent_policy,
                    groups_claim: spec.groups_claim,
                    roles_claim: spec.roles_claim,
                    group_filter: spec.group_filter,
                    profile_in_id_token: spec.profile_in_id_token,
                    backchannel_logout_uri: spec.backchannel_logout_uri,
                },
            }
        );
        let mut secrets = Vec::new();
        if let Some(secret_hash) = new.secret_hash {
            secrets.push(try_run!(
                tx,
                InsertClientSecret {
                    id: Uuid::now_v7(),
                    application_id: new.id,
                    secret_hash,
                    now: new.now,
                }
            ));
        }
        tx.end(Self::End(TxEnd::Commit {
            output: ApplicationView {
                application,
                client,
                secrets,
            },
            report: (),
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

impl Processor<CreateApplication> for ApplicationService {
    type Output = CreatedApplication;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: CreateApplication) -> Result<CreatedApplication, Error> {
        let spec = self.checked(input.spec, input.client_type).await?;
        let id = ApplicationId::generate();
        let resource = application_resource(id);
        self.access
            .process(CreateAccessRule {
                resource: resource.clone(),
                owner: Some(input.guard.subject().caller.subject()),
            })
            .await?;
        let client_secret = (input.client_type == ClientType::Confidential)
            .then(|| token::generate(CLIENT_SECRET_PREFIX));
        let created = committed(
            self.db
                .process(Transaction(CreateApplicationFlow::Start(NewApplication {
                    id,
                    client_type: input.client_type,
                    spec,
                    secret_hash: client_secret.as_deref().map(token::hash),
                    now: now_utc()?,
                })))
                .await,
        );
        let application = match created {
            Ok(application) => application,
            Err(error) => {
                if let Err(cleanup) = self.access.process(DeleteAccessRule { resource }).await {
                    tracing::warn!(error = %cleanup, application = %id.0, "could not delete the access rule of an application that was not stored");
                }
                return Err(error);
            }
        };
        self.publisher
            .publish(ApplicationCreated {
                application_id: id.0,
            })
            .await?;
        Ok(CreatedApplication {
            application,
            client_secret,
        })
    }
}

impl Processor<GetApplication> for ApplicationService {
    type Output = ApplicationView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: GetApplication) -> Result<ApplicationView, Error> {
        let application = self
            .db
            .process(FindApplication { id: input.id })
            .await?
            .ok_or(Error::NotFound)?;
        let client = self
            .db
            .process(FindOidcClient {
                application_id: input.id,
            })
            .await?
            .ok_or(Error::NotFound)?;
        let secrets = self.live_secrets(input.id, now_utc()?).await?;
        Ok(ApplicationView {
            application,
            client,
            secrets,
        })
    }
}

impl Processor<ListApplications> for ApplicationService {
    type Output = Vec<ApplicationView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: ListApplications) -> Result<Vec<ApplicationView>, Error> {
        let applications = self.db.process(ListApplicationRows).await?;
        let mut clients: HashMap<ApplicationId, OidcClientEntity> = self
            .db
            .process(OidcClientsOf {
                application_ids: applications.iter().map(|app| app.id.0).collect(),
            })
            .await?
            .into_iter()
            .map(|client| (client.application_id, client))
            .collect();
        Ok(applications
            .into_iter()
            .filter_map(|application| {
                let client = clients.remove(&application.id)?;
                Some(ApplicationView {
                    application,
                    client,
                    secrets: Vec::new(),
                })
            })
            .collect())
    }
}

impl Processor<GetProviderInfo> for ApplicationService {
    type Output = ProviderEndpoints;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: GetProviderInfo) -> Result<ProviderEndpoints, Error> {
        let config = self
            .config
            .process(LoadConfig::<ApplicationConnectionConfig>::new())
            .await?;
        Ok(provider_endpoints(&config.issuer))
    }
}

/// What an update's transaction stores.
struct ChangedApplication {
    id: ApplicationId,
    spec: CheckedSpec,
    now: PrimitiveDateTime,
}

enum UpdateApplicationFlow {
    Start(ChangedApplication),
    End(TxEnd<UpdateApplicationFlow>),
}

tx_effect! {
    enum UpdateApplicationEffect { write ApplicationEntity, write OidcClientEntity }
}

impl From<TxEnd<UpdateApplicationFlow>> for UpdateApplicationFlow {
    fn from(end: TxEnd<UpdateApplicationFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for UpdateApplicationFlow {
    type Capability = UpdateApplicationEffect;
    type Database = Postgres;
    type Commit = (ApplicationEntity, OidcClientEntity);
    type Abort = Error;
    type Report = ();

    async fn step(mut tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let changed = match state {
            Self::Start(changed) => changed,
            end @ Self::End(_) => return tx.end(end).await,
        };
        let spec = changed.spec;
        let Some(application) = try_run!(
            tx,
            UpdateApplicationRow {
                id: changed.id,
                name: spec.name,
                icon_url: spec.icon_url,
                launch_url: spec.launch_url,
                now: changed.now,
            }
        ) else {
            bail!(tx, Error::NotFound);
        };
        let Some(client) = try_run!(
            tx,
            UpdateOidcClient {
                application_id: changed.id,
                redirect_uris: spec.redirect_uris,
                post_logout_redirect_uris: spec.post_logout_redirect_uris,
                allowed_scopes: spec.allowed_scopes,
                access_token_lifetime_secs: spec.access_token_lifetime_secs,
                id_token_lifetime_secs: spec.id_token_lifetime_secs,
                refresh_token_lifetime_secs: spec.refresh_token_lifetime_secs,
                consent_policy: spec.consent_policy,
                groups_claim: spec.groups_claim,
                roles_claim: spec.roles_claim,
                group_filter: spec.group_filter,
                profile_in_id_token: spec.profile_in_id_token,
                backchannel_logout_uri: spec.backchannel_logout_uri,
            }
        ) else {
            bail!(tx, Error::NotFound);
        };
        tx.end(Self::End(TxEnd::Commit {
            output: (application, client),
            report: (),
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

impl Processor<UpdateApplication> for ApplicationService {
    type Output = ApplicationView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: UpdateApplication) -> Result<ApplicationView, Error> {
        // The client type never changes, so it may be read outside the
        // transaction.
        let current = self
            .db
            .process(FindOidcClient {
                application_id: input.id,
            })
            .await?
            .ok_or(Error::NotFound)?;
        let spec = self.checked(input.spec, current.client_type).await?;
        let now = now_utc()?;
        let (application, client) = committed(
            self.db
                .process(Transaction(UpdateApplicationFlow::Start(
                    ChangedApplication {
                        id: input.id,
                        spec,
                        now,
                    },
                )))
                .await,
        )?;
        self.publisher
            .publish(ApplicationUpdated {
                application_id: input.id.0,
            })
            .await?;
        let secrets = self.live_secrets(input.id, now).await?;
        Ok(ApplicationView {
            application,
            client,
            secrets,
        })
    }
}

impl Processor<DeleteApplication> for ApplicationService {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: DeleteApplication) -> Result<(), Error> {
        self.db
            .process(FindApplication { id: input.id })
            .await?
            .ok_or(Error::NotFound)?;
        // The rule goes first: if the process dies before the application
        // is deleted, the application has no rule, which admits nobody, and
        // a retry still works because deleting a rule is idempotent.
        self.access
            .process(DeleteAccessRule {
                resource: application_resource(input.id),
            })
            .await?;
        self.db
            .process(DeleteApplicationRow { id: input.id })
            .await?;
        self.publisher
            .publish(ApplicationDeleted {
                application_id: input.id.0,
            })
            .await?;
        Ok(())
    }
}
