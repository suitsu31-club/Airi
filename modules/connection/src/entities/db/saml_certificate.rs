//! The `connection.saml_certificate` table: the self-signed certificates
//! SAML messages are signed with, and where each is in its rotation.

use sqlx::PgConnection;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

text_enum! {
    /// Where a certificate is in its rotation.
    pub enum SamlCertificateState ("SAML certificate state") {
        /// Published, not signing yet.
        Pending = "pending",
        /// Signs; published.
        Active = "active",
        /// Unpublished; its private key is erased.
        Retired = "retired",
    }
}

/// A row of `connection.saml_certificate`.
///
/// At most one certificate is active and at most one pending.
/// `private_key` is `None` exactly when retired; `activated_at` is `None`
/// exactly when pending; `retired_at` is set exactly when retired.
#[derive(Debug, Clone)]
pub struct SamlCertificateEntity {
    pub id: Uuid,
    pub state: SamlCertificateState,
    /// PKCS#8 DER of the RSA-2048 private key.
    pub private_key: Option<Vec<u8>>,
    /// DER of the self-signed X.509 certificate.
    pub certificate: Vec<u8>,
    /// UTC. The certificate's notAfter.
    pub not_after: PrimitiveDateTime,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC.
    pub activated_at: Option<PrimitiveDateTime>,
    /// UTC.
    pub retired_at: Option<PrimitiveDateTime>,
}

impl Entity for SamlCertificateEntity {}

/// Add a certificate created at `now`, `Active` (activated at `now`) or
/// `Pending`. `None` if a certificate in that state exists already.
#[derive(Debug)]
pub struct InsertSamlCertificate {
    pub id: Uuid,
    pub state: SamlCertificateState,
    pub private_key: Vec<u8>,
    pub certificate: Vec<u8>,
    pub not_after: PrimitiveDateTime,
    pub now: PrimitiveDateTime,
}

impl Query for InsertSamlCertificate {
    type Effect = Write<SamlCertificateEntity>;
}

impl Execute<PgSource> for InsertSamlCertificate {
    type Output = Option<SamlCertificateEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let activated_at = (self.state == SamlCertificateState::Active).then_some(self.now);
        sqlx::query_as!(
            SamlCertificateEntity,
            r#"
            INSERT INTO "connection"."saml_certificate"
                ("id", "state", "private_key", "certificate", "not_after", "created_at",
                 "activated_at")
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            ON CONFLICT DO NOTHING
            RETURNING
                "id", "state" AS "state: SamlCertificateState", "private_key", "certificate",
                "not_after", "created_at", "activated_at", "retired_at"
            "#,
            self.id,
            self.state as SamlCertificateState,
            self.private_key,
            self.certificate,
            self.not_after,
            self.now,
            activated_at,
        )
        .fetch_optional(conn)
        .await
    }
}

/// The certificate in `state`, if any. Meant for `Active` and `Pending`, of
/// which there is at most one.
#[derive(Debug, Clone, Copy)]
pub struct FindSamlCertificateInState {
    pub state: SamlCertificateState,
}

impl Query for FindSamlCertificateInState {
    type Effect = Read<SamlCertificateEntity>;
}

impl Execute<PgSource> for FindSamlCertificateInState {
    type Output = Option<SamlCertificateEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            SamlCertificateEntity,
            r#"
            SELECT
                "id", "state" AS "state: SamlCertificateState", "private_key", "certificate",
                "not_after", "created_at", "activated_at", "retired_at"
            FROM "connection"."saml_certificate"
            WHERE "state" = $1
            LIMIT 1
            "#,
            self.state as SamlCertificateState,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Every certificate not retired, oldest first.
#[derive(Debug, Clone, Copy)]
pub struct UnretiredSamlCertificates;

impl Query for UnretiredSamlCertificates {
    type Effect = Read<SamlCertificateEntity>;
}

impl Execute<PgSource> for UnretiredSamlCertificates {
    type Output = Vec<SamlCertificateEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            SamlCertificateEntity,
            r#"
            SELECT
                "id", "state" AS "state: SamlCertificateState", "private_key", "certificate",
                "not_after", "created_at", "activated_at", "retired_at"
            FROM "connection"."saml_certificate"
            WHERE "state" <> 'retired'
            ORDER BY "created_at"
            "#,
        )
        .fetch_all(conn)
        .await
    }
}

/// Every certificate, newest first.
#[derive(Debug, Clone, Copy)]
pub struct AllSamlCertificates;

impl Query for AllSamlCertificates {
    type Effect = Read<SamlCertificateEntity>;
}

impl Execute<PgSource> for AllSamlCertificates {
    type Output = Vec<SamlCertificateEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            SamlCertificateEntity,
            r#"
            SELECT
                "id", "state" AS "state: SamlCertificateState", "private_key", "certificate",
                "not_after", "created_at", "activated_at", "retired_at"
            FROM "connection"."saml_certificate"
            ORDER BY "created_at" DESC
            "#,
        )
        .fetch_all(conn)
        .await
    }
}

/// The active certificate is retired at `now`, and its private key erased.
/// How many rows changed: 0 if there is no active certificate.
#[derive(Debug, Clone, Copy)]
pub struct RetireActiveSamlCertificate {
    pub now: PrimitiveDateTime,
}

impl Query for RetireActiveSamlCertificate {
    type Effect = Write<SamlCertificateEntity>;
}

impl Execute<PgSource> for RetireActiveSamlCertificate {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"
            UPDATE "connection"."saml_certificate"
            SET "state" = 'retired', "private_key" = NULL, "retired_at" = $1
            WHERE "state" = 'active'
            "#,
            self.now,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// The pending certificate `id` starts signing at `now`; `None` if it is
/// not pending.
#[derive(Debug, Clone, Copy)]
pub struct ActivatePendingSamlCertificate {
    pub id: Uuid,
    pub now: PrimitiveDateTime,
}

impl Query for ActivatePendingSamlCertificate {
    type Effect = Write<SamlCertificateEntity>;
}

impl Execute<PgSource> for ActivatePendingSamlCertificate {
    type Output = Option<SamlCertificateEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            SamlCertificateEntity,
            r#"
            UPDATE "connection"."saml_certificate" SET "state" = 'active', "activated_at" = $2
            WHERE "id" = $1 AND "state" = 'pending'
            RETURNING
                "id", "state" AS "state: SamlCertificateState", "private_key", "certificate",
                "not_after", "created_at", "activated_at", "retired_at"
            "#,
            self.id,
            self.now,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Delete the pending certificate `id`. How many rows changed: 0 if it is
/// not pending.
#[derive(Debug, Clone, Copy)]
pub struct DeletePendingSamlCertificate {
    pub id: Uuid,
}

impl Query for DeletePendingSamlCertificate {
    type Effect = Write<SamlCertificateEntity>;
}

impl Execute<PgSource> for DeletePendingSamlCertificate {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"
            DELETE FROM "connection"."saml_certificate"
            WHERE "id" = $1 AND "state" = 'pending'
            "#,
            self.id,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}
