//! `SamlCertificateService`: the self-signed certificates SAML messages are
//! signed with, and their rotation.
//!
//! One certificate is active and signs. Service providers seldom re-read
//! the IdP metadata, so a rotation is manual and has two steps: starting it
//! creates a pending certificate, published beside the active one so
//! administrators can hand it to the service providers; activating it makes
//! it sign and retires the old one, which leaves the metadata and loses its
//! private key. A pending certificate can be cancelled (deleted) instead.
//! The first active certificate is created when one is first needed.

use crate::entities::db::saml_certificate::{
    ActivatePendingSamlCertificate, AllSamlCertificates, DeletePendingSamlCertificate,
    FindSamlCertificateInState, InsertSamlCertificate, RetireActiveSamlCertificate,
    SamlCertificateEntity, SamlCertificateState, UnretiredSamlCertificates,
};
use crate::entities::redis::document::{DOCUMENTS, SAML_METADATA_DOCUMENT};
use crate::permissions::{ReadSigningKeys, WriteSigningKeys};
use crate::services::{bail, now_utc, try_run};
use crate::utils::saml::self_signed_certificate;
use crate::utils::signing_key::generate_rsa_key;
use anyhow::anyhow;
use base::Error;
use base::entities::redis::RedisDb;
use kanau::processor::Processor;
use membership::services::access::{Allowed, Guard};
use membership::services::authz_cache::committed;
use rebac::Organization;
use sqlx::Postgres;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::sqlx::transaction::{Either, Transaction, Tx, TxEnd, TxFlow, TxState};
use wakuwaku::entity::{Db, ReadWrite, tx_effect};

/// The caller may read the certificates.
type ReadGuard = Guard<Organization, Allowed<ReadSigningKeys, Organization>>;
/// The caller may rotate the certificates.
type WriteGuard = Guard<Organization, Allowed<WriteSigningKeys, Organization>>;

/// Holds the SAML signing certificates and rotates them.
#[derive(Clone)]
pub struct SamlCertificateService {
    db: Db<PgSource, ReadWrite>,
    redis: RedisDb<ReadWrite>,
}

impl SamlCertificateService {
    pub const fn new(db: Db<PgSource, ReadWrite>, redis: RedisDb<ReadWrite>) -> Self {
        Self { db, redis }
    }
}

/// The DER of every published certificate: the active one, then the
/// pending one. Creates an active certificate if there is none.
pub struct PublishedSamlCertificates;

/// The key and certificate SAML messages are signed with: the active
/// certificate's. Creates an active certificate if there is none.
pub struct ActiveSamlCredential;

/// What signs a SAML message.
#[derive(Clone)]
pub struct SamlCredential {
    /// PKCS#8 DER.
    pub private_key: Vec<u8>,
    /// DER.
    pub certificate: Vec<u8>,
}

/// Every certificate, newest first. Creates an active certificate if there
/// is none.
pub struct ListSamlCertificates {
    pub guard: ReadGuard,
}

/// Start a rotation: create a pending certificate unless there is one, and
/// return it.
pub struct StartSamlCertificateRotation {
    pub guard: WriteGuard,
}

/// Make the pending certificate `id` the active one and retire the active
/// one. `NotFound` unless `id` is pending.
pub struct ActivateSamlCertificate {
    pub guard: WriteGuard,
    pub id: Uuid,
}

/// Delete the pending certificate `id`. `NotFound` unless `id` is pending.
pub struct CancelSamlCertificateRotation {
    pub guard: WriteGuard,
    pub id: Uuid,
}

/// A certificate, without its private key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SamlCertificateView {
    pub id: Uuid,
    pub state: SamlCertificateState,
    /// DER.
    pub certificate: Vec<u8>,
    /// UTC.
    pub not_after: PrimitiveDateTime,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC.
    pub activated_at: Option<PrimitiveDateTime>,
    /// UTC.
    pub retired_at: Option<PrimitiveDateTime>,
}

impl From<SamlCertificateEntity> for SamlCertificateView {
    fn from(entity: SamlCertificateEntity) -> Self {
        Self {
            id: entity.id,
            state: entity.state,
            certificate: entity.certificate,
            not_after: entity.not_after,
            created_at: entity.created_at,
            activated_at: entity.activated_at,
            retired_at: entity.retired_at,
        }
    }
}

impl SamlCertificateService {
    /// Forget the cached IdP metadata, so the next request renders the
    /// certificates as they are.
    async fn forget_metadata(&self) {
        if let Err(error) = self
            .redis
            .process(DOCUMENTS.remove(SAML_METADATA_DOCUMENT))
            .await
        {
            // The entry expires within a minute anyway.
            tracing::error!(%error, "could not drop the cached SAML metadata");
        }
    }

    /// Insert a fresh certificate in `state` at `now`; `None` if a
    /// certificate in that state exists already.
    async fn create(
        &self,
        state: SamlCertificateState,
        now: PrimitiveDateTime,
    ) -> Result<Option<SamlCertificateEntity>, Error> {
        let (private_key, certificate, not_after) = tokio::task::spawn_blocking(move || {
            let private_key = generate_rsa_key()?;
            let (certificate, not_after) = self_signed_certificate(&private_key, now)?;
            Ok::<_, Error>((private_key, certificate, not_after))
        })
        .await
        .map_err(|error| Error::Io(anyhow::Error::new(error)))??;
        Ok(self
            .db
            .process(InsertSamlCertificate {
                id: Uuid::now_v7(),
                state,
                private_key,
                certificate,
                not_after,
                now,
            })
            .await?)
    }

    /// The active certificate, created if there is none. Of two replicas
    /// creating one at once, one loses on the unique index and reads the
    /// winner's.
    async fn ensure_active(&self) -> Result<SamlCertificateEntity, Error> {
        let active = FindSamlCertificateInState {
            state: SamlCertificateState::Active,
        };
        if let Some(certificate) = self.db.process(active).await? {
            return Ok(certificate);
        }
        let certificate = match self
            .create(SamlCertificateState::Active, now_utc()?)
            .await?
        {
            Some(certificate) => certificate,
            None => self
                .db
                .process(active)
                .await?
                .ok_or_else(|| Error::Io(anyhow!("the active SAML certificate vanished")))?,
        };
        self.forget_metadata().await;
        Ok(certificate)
    }
}

/// The position of a published certificate in the IdP metadata.
const fn publication_order(state: SamlCertificateState) -> u8 {
    match state {
        SamlCertificateState::Active => 0,
        SamlCertificateState::Pending => 1,
        SamlCertificateState::Retired => 2,
    }
}

impl Processor<PublishedSamlCertificates> for SamlCertificateService {
    type Output = Vec<Vec<u8>>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: PublishedSamlCertificates) -> Result<Vec<Vec<u8>>, Error> {
        self.ensure_active().await?;
        let mut certificates = self.db.process(UnretiredSamlCertificates).await?;
        certificates.sort_by_key(|certificate| publication_order(certificate.state));
        Ok(certificates
            .into_iter()
            .map(|certificate| certificate.certificate)
            .collect())
    }
}

impl Processor<ActiveSamlCredential> for SamlCertificateService {
    type Output = SamlCredential;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: ActiveSamlCredential) -> Result<SamlCredential, Error> {
        let active = self.ensure_active().await?;
        Ok(SamlCredential {
            private_key: active.private_key.ok_or_else(|| {
                Error::Io(anyhow!("the active SAML certificate has no private key"))
            })?,
            certificate: active.certificate,
        })
    }
}

impl Processor<ListSamlCertificates> for SamlCertificateService {
    type Output = Vec<SamlCertificateView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: ListSamlCertificates) -> Result<Vec<SamlCertificateView>, Error> {
        self.ensure_active().await?;
        Ok(self
            .db
            .process(AllSamlCertificates)
            .await?
            .into_iter()
            .map(SamlCertificateView::from)
            .collect())
    }
}

impl Processor<StartSamlCertificateRotation> for SamlCertificateService {
    type Output = SamlCertificateView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: StartSamlCertificateRotation) -> Result<SamlCertificateView, Error> {
        self.ensure_active().await?;
        let pending = FindSamlCertificateInState {
            state: SamlCertificateState::Pending,
        };
        if let Some(certificate) = self.db.process(pending).await? {
            return Ok(certificate.into());
        }
        let created = self
            .create(SamlCertificateState::Pending, now_utc()?)
            .await?;
        self.forget_metadata().await;
        let certificate = match created {
            Some(certificate) => certificate,
            None => self
                .db
                .process(pending)
                .await?
                .ok_or_else(|| Error::Io(anyhow!("the pending SAML certificate vanished")))?,
        };
        Ok(certificate.into())
    }
}

/// What an activation changes.
struct Activation {
    id: Uuid,
    now: PrimitiveDateTime,
}

enum ActivateFlow {
    Start(Activation),
    End(TxEnd<ActivateFlow>),
}

tx_effect! {
    enum ActivateEffect { write SamlCertificateEntity }
}

impl From<TxEnd<ActivateFlow>> for ActivateFlow {
    fn from(end: TxEnd<ActivateFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for ActivateFlow {
    type Capability = ActivateEffect;
    type Database = Postgres;
    /// The certificate activated.
    type Commit = SamlCertificateEntity;
    type Abort = Error;
    type Report = ();

    async fn step(mut tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let activation = match state {
            Self::Start(activation) => activation,
            end @ Self::End(_) => return tx.end(end).await,
        };
        // The active certificate retires first, so the unique index never
        // sees two active ones; a failed activation rolls it back.
        try_run!(
            tx,
            RetireActiveSamlCertificate {
                now: activation.now,
            }
        );
        let Some(certificate) = try_run!(
            tx,
            ActivatePendingSamlCertificate {
                id: activation.id,
                now: activation.now,
            }
        ) else {
            bail!(tx, Error::NotFound);
        };
        tx.end(Self::End(TxEnd::Commit {
            output: certificate,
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

impl Processor<ActivateSamlCertificate> for SamlCertificateService {
    type Output = SamlCertificateView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ActivateSamlCertificate) -> Result<SamlCertificateView, Error> {
        let certificate = committed(
            self.db
                .process(Transaction(ActivateFlow::Start(Activation {
                    id: input.id,
                    now: now_utc()?,
                })))
                .await,
        )?;
        self.forget_metadata().await;
        Ok(certificate.into())
    }
}

impl Processor<CancelSamlCertificateRotation> for SamlCertificateService {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: CancelSamlCertificateRotation) -> Result<(), Error> {
        let deleted = self
            .db
            .process(DeletePendingSamlCertificate { id: input.id })
            .await?;
        if deleted == 0 {
            return Err(Error::NotFound);
        }
        self.forget_metadata().await;
        Ok(())
    }
}
