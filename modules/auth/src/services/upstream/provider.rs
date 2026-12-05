//! `UpstreamProviderService`: the upstream providers an administrator
//! configures at run time.
//!
//! A provider is an OpenID provider at an issuer, or one of the presets:
//! Google (OpenID Connect at `https://accounts.google.com`), GitHub and
//! Discord. Its kind and issuer are fixed once it exists, since the accounts
//! linked through it are named by that issuer's subjects.
//!
//! The client secret is write-only: it is encrypted here with the key of
//! the deployment's secrets at rest (`MAILER_SECRET_KEY`, which also
//! encrypts the SMTP credentials), bound to the provider's ID, and no output
//! carries it back.

use super::UpstreamError;
use crate::entities::db::upstream_provider::{
    ClientSecret, DeleteUpstreamProvider, InsertUpstreamProvider, ListUpstreamProviders,
    UpdateUpstreamProvider, UpstreamKind, UpstreamProviderEntity, UpstreamProviderId,
};
use crate::events::audit::{
    UPSTREAM_PROVIDER_CREATED, UPSTREAM_PROVIDER_DELETED, UPSTREAM_PROVIDER_UPDATED,
};
use crate::permissions::{ReadUpstreamProviders, WriteUpstreamProviders};
use crate::services::now_utc;
use crate::utils::name::ValidCredentialName;
use crate::utils::upstream::{ValidClientId, ValidClientSecret, ValidIssuer};
use anyhow::anyhow;
use base::Error;
use base::events::audit::AuditRecord;
use kanau::processor::Processor;
use membership::services::access::{Allowed, Guard};
use rebac::Organization;
use std::sync::Arc;
use time::PrimitiveDateTime;
use type_safe_data::encryption::Key256;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::Proven;
use zeroize::Zeroizing;

/// The caller may read the providers: `auth.upstream_providers.read`.
pub type ReadProvidersGuard = Guard<Organization, Allowed<ReadUpstreamProviders, Organization>>;
/// The caller may change them: `auth.upstream_providers.write`.
pub type WriteProvidersGuard = Guard<Organization, Allowed<WriteUpstreamProviders, Organization>>;

/// Creates, changes, lists and deletes upstream providers.
#[derive(Clone)]
pub struct UpstreamProviderService {
    db: Db<PgSource, ReadWrite>,
    secret_key: Option<Arc<Key256>>,
    publisher: Publisher,
}

impl UpstreamProviderService {
    /// `secret_key` is `MAILER_SECRET_KEY`; `None` while it is unset, which
    /// refuses to store a client secret.
    pub const fn new(
        db: Db<PgSource, ReadWrite>,
        secret_key: Option<Arc<Key256>>,
        publisher: Publisher,
    ) -> Self {
        Self {
            db,
            secret_key,
            publisher,
        }
    }
}

/// Where a provider is.
#[derive(Debug)]
pub enum ProviderLocation {
    /// An OpenID provider, found by its issuer's discovery document.
    Oidc(Proven<String, ValidIssuer>),
    Google,
    Github,
    Discord,
}

impl ProviderLocation {
    fn columns(&self) -> (UpstreamKind, Option<String>) {
        match self {
            Self::Oidc(issuer) => (UpstreamKind::Oidc, Some(issuer.subject().clone())),
            Self::Google => (UpstreamKind::Google, None),
            Self::Github => (UpstreamKind::Github, None),
            Self::Discord => (UpstreamKind::Discord, None),
        }
    }
}

/// A provider as administrators see it: without its client secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderView {
    pub id: UpstreamProviderId,
    pub kind: UpstreamKind,
    pub display_name: String,
    /// Set for [`UpstreamKind::Oidc`] only.
    pub issuer: Option<String>,
    pub client_id: String,
    pub link_by_verified_email: bool,
    pub enabled: bool,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC.
    pub updated_at: PrimitiveDateTime,
}

impl From<UpstreamProviderEntity> for ProviderView {
    fn from(row: UpstreamProviderEntity) -> Self {
        Self {
            id: row.id,
            kind: row.kind,
            display_name: row.display_name,
            issuer: row.issuer,
            client_id: row.client_id,
            link_by_verified_email: row.link_by_verified_email,
            enabled: row.enabled,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

/// Add a provider.
#[derive(Debug)]
pub struct CreateProvider {
    pub guard: WriteProvidersGuard,
    pub location: ProviderLocation,
    /// What the sign-in page calls it.
    pub display_name: Proven<String, ValidCredentialName>,
    pub client_id: Proven<String, ValidClientId>,
    pub client_secret: Proven<String, ValidClientSecret>,
    /// Let a first sign-in with no link link to the active member who has
    /// the account's address, verified by the provider and in the
    /// directory.
    pub link_by_verified_email: bool,
    pub enabled: bool,
}

/// Change provider `id`; its kind and issuer stay, and so does its client
/// secret unless `client_secret` is set. `NotFound` for an unknown one.
#[derive(Debug)]
pub struct UpdateProvider {
    pub guard: WriteProvidersGuard,
    pub id: UpstreamProviderId,
    pub display_name: Proven<String, ValidCredentialName>,
    pub client_id: Proven<String, ValidClientId>,
    pub client_secret: Option<Proven<String, ValidClientSecret>>,
    pub link_by_verified_email: bool,
    pub enabled: bool,
}

/// Every provider, oldest first.
#[derive(Debug)]
pub struct ListProviders {
    pub guard: ReadProvidersGuard,
}

/// Delete provider `id`. `NotFound` for an unknown one;
/// [`UpstreamError::ProviderInUse`] while an account is linked through it:
/// disable it instead.
#[derive(Debug)]
pub struct DeleteProvider {
    pub guard: WriteProvidersGuard,
    pub id: UpstreamProviderId,
}

/// `secret` encrypted with `key` for provider `id`.
fn encrypt(key: &Key256, id: UpstreamProviderId, secret: &str) -> Result<ClientSecret, Error> {
    ClientSecret::encrypt(key, secret, &id.client_secret_associated_data())
        .map_err(|error| Error::Io(error.into()))
}

/// The client secret of `provider`, decrypted with `key`; a missing key or
/// a ciphertext under another key is a configuration error.
pub(crate) fn client_secret(
    key: Option<&Key256>,
    provider: &UpstreamProviderEntity,
) -> Result<Zeroizing<String>, Error> {
    let key = key.ok_or_else(|| {
        Error::BusinessPanic(anyhow!(
            "MAILER_SECRET_KEY is unset; it is needed to decrypt upstream client secrets"
        ))
    })?;
    provider
        .client_secret_encrypted
        .decrypt(key, &provider.id.client_secret_associated_data())
        .map_err(|error| {
            Error::BusinessPanic(anyhow!(
                "the client secret of upstream provider {} does not decrypt: {error}",
                provider.id.0
            ))
        })
}

impl UpstreamProviderService {
    fn key(&self) -> Result<&Key256, Error> {
        self.secret_key.as_deref().ok_or_else(|| {
            Error::BusinessPanic(anyhow!(
                "MAILER_SECRET_KEY is unset; it is needed to store upstream client secrets"
            ))
        })
    }
}

impl Processor<CreateProvider> for UpstreamProviderService {
    type Output = ProviderView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: CreateProvider) -> Result<ProviderView, Error> {
        // The secret is bound to the ID, so it exists before the row.
        let id = UpstreamProviderId::generate();
        let client_secret = encrypt(self.key()?, id, input.client_secret.subject())?;
        let (kind, issuer) = input.location.columns();
        let row = self
            .db
            .process(InsertUpstreamProvider {
                id,
                kind,
                display_name: input.display_name.subject().clone(),
                issuer,
                client_id: input.client_id.subject().clone(),
                client_secret,
                link_by_verified_email: input.link_by_verified_email,
                enabled: input.enabled,
                at: now_utc()?,
            })
            .await?;
        AuditRecord::new(UPSTREAM_PROVIDER_CREATED)
            .caller(&input.guard.subject().caller)
            .detail("provider_id", id.0.to_string())
            .detail("enabled", input.enabled)
            .publish(&self.publisher)
            .await?;
        Ok(row.into())
    }
}

impl Processor<UpdateProvider> for UpstreamProviderService {
    type Output = ProviderView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: UpdateProvider) -> Result<ProviderView, Error> {
        let client_secret_changed = input.client_secret.is_some();
        let client_secret = input
            .client_secret
            .map(|secret| encrypt(self.key()?, input.id, secret.subject()))
            .transpose()?;
        let row = self
            .db
            .process(UpdateUpstreamProvider {
                id: input.id,
                display_name: input.display_name.subject().clone(),
                client_id: input.client_id.subject().clone(),
                client_secret,
                link_by_verified_email: input.link_by_verified_email,
                enabled: input.enabled,
                at: now_utc()?,
            })
            .await?;
        let row = row.ok_or(Error::NotFound)?;
        AuditRecord::new(UPSTREAM_PROVIDER_UPDATED)
            .caller(&input.guard.subject().caller)
            .detail("provider_id", input.id.0.to_string())
            .detail("enabled", input.enabled)
            .detail("client_secret_changed", client_secret_changed)
            .publish(&self.publisher)
            .await?;
        Ok(row.into())
    }
}

impl Processor<ListProviders> for UpstreamProviderService {
    type Output = Vec<ProviderView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _input: ListProviders) -> Result<Vec<ProviderView>, Error> {
        let rows = self.db.process(ListUpstreamProviders).await?;
        Ok(rows.into_iter().map(ProviderView::from).collect())
    }
}

impl Processor<DeleteProvider> for UpstreamProviderService {
    type Output = ();
    type Error = UpstreamError;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: DeleteProvider) -> Result<(), UpstreamError> {
        let deleted = self
            .db
            .process(DeleteUpstreamProvider { id: input.id })
            .await
            .map_err(|error| match &error {
                // An identity is linked through it.
                sqlx::Error::Database(db) if db.is_foreign_key_violation() => {
                    UpstreamError::ProviderInUse
                }
                _ => Error::from(error).into(),
            })?;
        if !deleted {
            return Err(Error::NotFound.into());
        }
        AuditRecord::new(UPSTREAM_PROVIDER_DELETED)
            .caller(&input.guard.subject().caller)
            .detail("provider_id", input.id.0.to_string())
            .publish(&self.publisher)
            .await
            .map_err(Error::from)?;
        Ok(())
    }
}
