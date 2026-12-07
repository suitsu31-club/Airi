//! `ApplicationService`: the registry of applications, with the settings of
//! the protocol each speaks: an OIDC client, the hosts a reverse proxy
//! protects (forward-auth), or a SAML 2.0 service provider and the
//! attributes released to it.
//!
//! An application is created with its protocol settings, its first client
//! secret (confidential OIDC clients only) and its access rule in
//! `membership`, which admits only the caller who created it until someone
//! changes it. The rule is not in the application's transaction: it is
//! created first and deleted again if the application can't be stored, and
//! deleting an application deletes its rule first, so an application never
//! exists without a rule that admits nobody. An application's protocol
//! never changes.

use crate::config::ApplicationConnectionConfig;
use crate::entities::db::application::{
    ApplicationEntity, ApplicationId, DeleteApplication as DeleteApplicationRow, FindApplication,
    InsertApplication, ListApplications as ListApplicationRows, Protocol,
    UpdateApplication as UpdateApplicationRow,
};
use crate::entities::db::client_secret::{
    ClientSecretEntity, ClientSecretsOf, InsertClientSecret, is_live,
};
use crate::entities::db::oidc_client::{
    ClientType, FindOidcClient, InsertOidcClient, OidcClientEntity, OidcClientsOf, UpdateOidcClient,
};
use crate::entities::db::proxy_host::{
    DeleteProxyHostsOf, InsertProxyHost, ProxyHostEntity, ProxyHostsOf,
};
use crate::entities::db::saml_attribute::{
    DeleteSamlAttributesOf, InsertSamlAttribute, SamlAttributeEntity, SamlAttributesOf,
};
use crate::entities::db::saml_service_provider::{
    FindSamlServiceProvider, InsertSamlServiceProvider, SamlServiceProviderEntity,
    SamlServiceProvidersOf, UpdateSamlServiceProvider,
};
use crate::events::application::{ApplicationCreated, ApplicationDeleted, ApplicationUpdated};
use crate::permissions::{ReadApplications, WriteApplications};
use crate::services::oidc_metadata::{ProviderEndpoints, provider_endpoints};
use crate::services::saml::{ImportedServiceProvider, import_sp_metadata};
use crate::services::spec::{
    ApplicationSpec, CheckedOidcClient, CheckedProtocol, CheckedSaml, CheckedSpec, check_spec,
};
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

/// An application with the settings of its protocol.
#[derive(Debug, Clone)]
pub struct ApplicationView {
    pub application: ApplicationEntity,
    pub settings: ProtocolView,
}

/// The settings of the protocol an application speaks.
#[derive(Debug, Clone)]
pub enum ProtocolView {
    Oidc {
        client: OidcClientEntity,
        /// The client's unexpired secrets, newest first; empty in lists.
        secrets: Vec<ClientSecretEntity>,
    },
    Proxy {
        /// The hosts a reverse proxy protects for it, sorted.
        hosts: Vec<String>,
    },
    Saml {
        provider: SamlServiceProviderEntity,
        /// The attributes released to it, sorted by name.
        attributes: Vec<SamlAttributeEntity>,
    },
}

/// An application just registered, and its first client secret
/// (confidential OIDC clients only). The secret is shown only here.
#[derive(Debug)]
pub struct CreatedApplication {
    pub application: ApplicationView,
    pub client_secret: Option<String>,
}

/// Register an application, and an access rule admitting only the caller.
/// `InvalidInput` if `spec` breaks a rule of [`check_spec`] (an OIDC client
/// needs `client_type`), or lists a host or SAML entity ID another
/// application has.
pub struct CreateApplication {
    pub guard: WriteApplicationsGuard,
    /// The type of the OIDC client; ignored for other protocols.
    pub client_type: Option<ClientType>,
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

/// Where relying parties and reverse proxies find this provider: its issuer
/// and endpoints.
pub struct GetProviderInfo {
    pub guard: ReadApplicationsGuard,
}

/// Replace an application's settings; its protocol and client type stay.
/// `InvalidInput` if `spec` is of another protocol, breaks a rule of
/// [`check_spec`] or lists a host or SAML entity ID another application
/// has; `NotFound` if it doesn't exist.
pub struct UpdateApplication {
    pub guard: WriteApplicationsGuard,
    pub id: ApplicationId,
    pub spec: ApplicationSpec,
}

/// Delete an application with its protocol settings, secrets and access
/// rule. `NotFound` if it doesn't exist.
pub struct DeleteApplication {
    pub guard: WriteApplicationsGuard,
    pub id: ApplicationId,
}

/// Read an SP metadata document into SAML settings to review
/// ([`import_sp_metadata`]); nothing is stored. `InvalidInput` if it can't
/// be read.
pub struct ImportSamlMetadata {
    pub guard: WriteApplicationsGuard,
    pub xml: String,
}

/// A host or SAML entity ID another application has is bad input.
fn taken_error(error: sqlx::Error) -> Error {
    match &error {
        sqlx::Error::Database(db) if db.is_unique_violation() => Error::InvalidInput,
        _ => Error::Database(error),
    }
}

/// The service provider and attribute rows of application
/// `application_id` with `checked` settings.
fn saml_rows(
    application_id: ApplicationId,
    checked: CheckedSaml,
) -> (SamlServiceProviderEntity, Vec<SamlAttributeEntity>) {
    let attributes = checked
        .attributes
        .into_iter()
        .map(|attribute| SamlAttributeEntity {
            application_id,
            name: attribute.name,
            name_format: attribute.name_format,
            source: attribute.source,
        })
        .collect();
    let provider = SamlServiceProviderEntity {
        application_id,
        entity_id: checked.entity_id,
        acs_urls: checked.acs_urls,
        name_id_format: checked.name_id_format,
        sp_certificate: checked.sp_certificate,
        slo_url: checked.slo_url,
        slo_binding: checked.slo_binding,
    };
    (provider, attributes)
}

/// The OIDC client row of application `application_id` with `checked`
/// settings.
fn oidc_client(
    application_id: ApplicationId,
    client_type: ClientType,
    checked: CheckedOidcClient,
) -> OidcClientEntity {
    OidcClientEntity {
        application_id,
        client_type,
        redirect_uris: checked.redirect_uris,
        post_logout_redirect_uris: checked.post_logout_redirect_uris,
        allowed_scopes: checked.allowed_scopes,
        access_token_lifetime_secs: checked.access_token_lifetime_secs,
        id_token_lifetime_secs: checked.id_token_lifetime_secs,
        refresh_token_lifetime_secs: checked.refresh_token_lifetime_secs,
        consent_policy: checked.consent_policy,
        groups_claim: checked.groups_claim,
        roles_claim: checked.roles_claim,
        group_filter: checked.group_filter,
        profile_in_id_token: checked.profile_in_id_token,
        backchannel_logout_uri: checked.backchannel_logout_uri,
        require_pkce: checked.require_pkce,
    }
}

impl ApplicationService {
    async fn checked(
        &self,
        spec: ApplicationSpec,
        client_type: Option<ClientType>,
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

    /// The hosts of application `id`, sorted.
    async fn hosts(&self, id: ApplicationId) -> Result<Vec<String>, Error> {
        Ok(self
            .db
            .process(ProxyHostsOf {
                application_ids: vec![id.0],
            })
            .await?
            .into_iter()
            .map(|row| row.host)
            .collect())
    }
}

/// What a new application's transaction stores.
struct NewApplication {
    id: ApplicationId,
    client_type: Option<ClientType>,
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
        write ProxyHostEntity,
        write SamlServiceProviderEntity,
        write SamlAttributeEntity,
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
        let protocol = match &spec.protocol {
            CheckedProtocol::Oidc(_) => Protocol::Oidc,
            CheckedProtocol::Proxy(_) => Protocol::Proxy,
            CheckedProtocol::Saml(_) => Protocol::Saml,
        };
        let application = try_run!(
            tx,
            InsertApplication {
                id: new.id,
                name: spec.name,
                icon_url: spec.icon_url,
                launch_url: spec.launch_url,
                protocol,
                now: new.now,
            }
        );
        let settings = match spec.protocol {
            CheckedProtocol::Oidc(checked) => {
                let Some(client_type) = new.client_type else {
                    bail!(tx, Error::InvalidInput);
                };
                let client = try_run!(
                    tx,
                    InsertOidcClient {
                        client: oidc_client(new.id, client_type, checked),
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
                ProtocolView::Oidc { client, secrets }
            }
            CheckedProtocol::Proxy(checked) => {
                for host in &checked.hosts {
                    let (next, result) = tx
                        .run(InsertProxyHost {
                            host: host.clone(),
                            application_id: new.id,
                        })
                        .await;
                    tx = next;
                    if let Err(error) = result {
                        bail!(tx, taken_error(error));
                    }
                }
                ProtocolView::Proxy {
                    hosts: checked.hosts,
                }
            }
            CheckedProtocol::Saml(checked) => {
                let (provider, attributes) = saml_rows(new.id, checked);
                let (next, result) = tx.run(InsertSamlServiceProvider { provider }).await;
                tx = next;
                let provider = match result {
                    Ok(provider) => provider,
                    Err(error) => bail!(tx, taken_error(error)),
                };
                for attribute in &attributes {
                    try_run!(
                        tx,
                        InsertSamlAttribute {
                            attribute: attribute.clone(),
                        }
                    );
                }
                ProtocolView::Saml {
                    provider,
                    attributes,
                }
            }
        };
        tx.end(Self::End(TxEnd::Commit {
            output: ApplicationView {
                application,
                settings,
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
        let confidential = matches!(spec.protocol, CheckedProtocol::Oidc(_))
            && input.client_type == Some(ClientType::Confidential);
        let client_secret = confidential.then(|| token::generate(CLIENT_SECRET_PREFIX));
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
        let settings = match application.protocol {
            Protocol::Oidc => {
                let client = self
                    .db
                    .process(FindOidcClient {
                        application_id: input.id,
                    })
                    .await?
                    .ok_or(Error::NotFound)?;
                let secrets = self.live_secrets(input.id, now_utc()?).await?;
                ProtocolView::Oidc { client, secrets }
            }
            Protocol::Proxy => ProtocolView::Proxy {
                hosts: self.hosts(input.id).await?,
            },
            Protocol::Saml => {
                let provider = self
                    .db
                    .process(FindSamlServiceProvider {
                        application_id: input.id,
                    })
                    .await?
                    .ok_or(Error::NotFound)?;
                let attributes = self
                    .db
                    .process(SamlAttributesOf {
                        application_ids: vec![input.id.0],
                    })
                    .await?;
                ProtocolView::Saml {
                    provider,
                    attributes,
                }
            }
        };
        Ok(ApplicationView {
            application,
            settings,
        })
    }
}

impl Processor<ListApplications> for ApplicationService {
    type Output = Vec<ApplicationView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: ListApplications) -> Result<Vec<ApplicationView>, Error> {
        let applications = self.db.process(ListApplicationRows).await?;
        let ids_of = |protocol: Protocol| {
            applications
                .iter()
                .filter(|app| app.protocol == protocol)
                .map(|app| app.id.0)
                .collect::<Vec<_>>()
        };
        let mut clients: HashMap<ApplicationId, OidcClientEntity> = self
            .db
            .process(OidcClientsOf {
                application_ids: ids_of(Protocol::Oidc),
            })
            .await?
            .into_iter()
            .map(|client| (client.application_id, client))
            .collect();
        let mut hosts: HashMap<ApplicationId, Vec<String>> = HashMap::new();
        for row in self
            .db
            .process(ProxyHostsOf {
                application_ids: ids_of(Protocol::Proxy),
            })
            .await?
        {
            hosts.entry(row.application_id).or_default().push(row.host);
        }
        let saml_ids = ids_of(Protocol::Saml);
        let mut providers: HashMap<ApplicationId, SamlServiceProviderEntity> = self
            .db
            .process(SamlServiceProvidersOf {
                application_ids: saml_ids.clone(),
            })
            .await?
            .into_iter()
            .map(|provider| (provider.application_id, provider))
            .collect();
        let mut attributes: HashMap<ApplicationId, Vec<SamlAttributeEntity>> = HashMap::new();
        for row in self
            .db
            .process(SamlAttributesOf {
                application_ids: saml_ids,
            })
            .await?
        {
            attributes.entry(row.application_id).or_default().push(row);
        }
        Ok(applications
            .into_iter()
            .filter_map(|application| {
                let settings = match application.protocol {
                    Protocol::Oidc => ProtocolView::Oidc {
                        client: clients.remove(&application.id)?,
                        secrets: Vec::new(),
                    },
                    Protocol::Proxy => ProtocolView::Proxy {
                        hosts: hosts.remove(&application.id).unwrap_or_default(),
                    },
                    Protocol::Saml => ProtocolView::Saml {
                        provider: providers.remove(&application.id)?,
                        attributes: attributes.remove(&application.id).unwrap_or_default(),
                    },
                };
                Some(ApplicationView {
                    application,
                    settings,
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
    enum UpdateApplicationEffect {
        write ApplicationEntity,
        write OidcClientEntity,
        write ProxyHostEntity,
        write SamlServiceProviderEntity,
        write SamlAttributeEntity,
    }
}

impl From<TxEnd<UpdateApplicationFlow>> for UpdateApplicationFlow {
    fn from(end: TxEnd<UpdateApplicationFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for UpdateApplicationFlow {
    type Capability = UpdateApplicationEffect;
    type Database = Postgres;
    /// The application, and its protocol settings without secrets.
    type Commit = (ApplicationEntity, ProtocolView);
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
        let settings = match spec.protocol {
            CheckedProtocol::Oidc(checked) => {
                let Some(client) = try_run!(
                    tx,
                    UpdateOidcClient {
                        application_id: changed.id,
                        redirect_uris: checked.redirect_uris,
                        post_logout_redirect_uris: checked.post_logout_redirect_uris,
                        allowed_scopes: checked.allowed_scopes,
                        access_token_lifetime_secs: checked.access_token_lifetime_secs,
                        id_token_lifetime_secs: checked.id_token_lifetime_secs,
                        refresh_token_lifetime_secs: checked.refresh_token_lifetime_secs,
                        consent_policy: checked.consent_policy,
                        groups_claim: checked.groups_claim,
                        roles_claim: checked.roles_claim,
                        group_filter: checked.group_filter,
                        profile_in_id_token: checked.profile_in_id_token,
                        backchannel_logout_uri: checked.backchannel_logout_uri,
                        require_pkce: checked.require_pkce,
                    }
                ) else {
                    bail!(tx, Error::NotFound);
                };
                ProtocolView::Oidc {
                    client,
                    secrets: Vec::new(),
                }
            }
            CheckedProtocol::Proxy(checked) => {
                try_run!(
                    tx,
                    DeleteProxyHostsOf {
                        application_id: changed.id,
                    }
                );
                for host in &checked.hosts {
                    let (next, result) = tx
                        .run(InsertProxyHost {
                            host: host.clone(),
                            application_id: changed.id,
                        })
                        .await;
                    tx = next;
                    if let Err(error) = result {
                        bail!(tx, taken_error(error));
                    }
                }
                ProtocolView::Proxy {
                    hosts: checked.hosts,
                }
            }
            CheckedProtocol::Saml(checked) => {
                let (provider, attributes) = saml_rows(changed.id, checked);
                let (next, result) = tx
                    .run(UpdateSamlServiceProvider {
                        application_id: changed.id,
                        entity_id: provider.entity_id,
                        acs_urls: provider.acs_urls,
                        name_id_format: provider.name_id_format,
                        sp_certificate: provider.sp_certificate,
                        slo_url: provider.slo_url,
                        slo_binding: provider.slo_binding,
                    })
                    .await;
                tx = next;
                let provider = match result {
                    Ok(Some(provider)) => provider,
                    Ok(None) => bail!(tx, Error::NotFound),
                    Err(error) => bail!(tx, taken_error(error)),
                };
                try_run!(
                    tx,
                    DeleteSamlAttributesOf {
                        application_id: changed.id,
                    }
                );
                for attribute in &attributes {
                    try_run!(
                        tx,
                        InsertSamlAttribute {
                            attribute: attribute.clone(),
                        }
                    );
                }
                ProtocolView::Saml {
                    provider,
                    attributes,
                }
            }
        };
        tx.end(Self::End(TxEnd::Commit {
            output: (application, settings),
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
        // The protocol and the client type never change, so they may be
        // read outside the transaction.
        let current = self
            .db
            .process(FindApplication { id: input.id })
            .await?
            .ok_or(Error::NotFound)?;
        if current.protocol != input.spec.protocol.protocol() {
            return Err(Error::InvalidInput);
        }
        let client_type = match current.protocol {
            Protocol::Oidc => Some(
                self.db
                    .process(FindOidcClient {
                        application_id: input.id,
                    })
                    .await?
                    .ok_or(Error::NotFound)?
                    .client_type,
            ),
            Protocol::Proxy | Protocol::Saml => None,
        };
        let spec = self.checked(input.spec, client_type).await?;
        let now = now_utc()?;
        let (application, mut settings) = committed(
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
        if let ProtocolView::Oidc { secrets, .. } = &mut settings {
            *secrets = self.live_secrets(input.id, now).await?;
        }
        Ok(ApplicationView {
            application,
            settings,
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

impl Processor<ImportSamlMetadata> for ApplicationService {
    type Output = ImportedServiceProvider;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ImportSamlMetadata) -> Result<ImportedServiceProvider, Error> {
        import_sp_metadata(&input.xml)
    }
}
