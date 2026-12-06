//! `app.connection.api.SamlCertificateService`.

use super::convert;
use crate::permissions::{ReadSigningKeys, WriteSigningKeys};
use crate::services::saml_certificate::{
    ActivateSamlCertificate, CancelSamlCertificateRotation, ListSamlCertificates,
    SamlCertificateService, StartSamlCertificateRotation,
};
use app_protobuf::connection::api as pb;
use app_protobuf::connection::api::saml_certificate_service_server::SamlCertificateService as SamlCertificateApi;
use base::Error;
use base::rpc::convert::uuid;
use base::rpc::guard;
use kanau::processor::Processor;
use membership::services::access::{Allowed, Guard};
use membership::services::resolver::PermissionResolver;
use rebac::{Caller, Organization};
use tonic::{Request, Response, Status};

/// The SAML signing certificates over gRPC.
#[derive(Clone)]
pub struct SamlCertificateRpc {
    certificates: SamlCertificateService,
    resolver: PermissionResolver,
}

impl SamlCertificateRpc {
    pub const fn new(certificates: SamlCertificateService, resolver: PermissionResolver) -> Self {
        Self {
            certificates,
            resolver,
        }
    }

    async fn write(
        &self,
        caller: Caller,
    ) -> Result<Guard<Organization, Allowed<WriteSigningKeys, Organization>>, Error> {
        guard::<_, Allowed<WriteSigningKeys, Organization>>(&self.resolver, caller, Organization)
            .await
    }
}

#[tonic::async_trait]
impl SamlCertificateApi for SamlCertificateRpc {
    #[tracing::instrument(skip_all, err)]
    async fn list_saml_certificates(
        &self,
        request: Request<pb::ListSamlCertificatesRequest>,
    ) -> Result<Response<pb::ListSamlCertificatesResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let guard = guard::<_, Allowed<ReadSigningKeys, Organization>>(
            &self.resolver,
            caller,
            Organization,
        )
        .await?;
        let certificates = self
            .certificates
            .process(ListSamlCertificates { guard })
            .await?;
        Ok(Response::new(pb::ListSamlCertificatesResponse {
            certificates: certificates
                .into_iter()
                .map(convert::saml_certificate)
                .collect(),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn start_saml_certificate_rotation(
        &self,
        request: Request<pb::StartSamlCertificateRotationRequest>,
    ) -> Result<Response<pb::SamlCertificate>, Status> {
        let caller = base::rpc::caller(&request)?;
        let guard = self.write(caller).await?;
        let certificate = self
            .certificates
            .process(StartSamlCertificateRotation { guard })
            .await?;
        Ok(Response::new(convert::saml_certificate(certificate)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn activate_saml_certificate(
        &self,
        request: Request<pb::ActivateSamlCertificateRequest>,
    ) -> Result<Response<pb::SamlCertificate>, Status> {
        let caller = base::rpc::caller(&request)?;
        let id = uuid(&request.get_ref().id)?;
        let guard = self.write(caller).await?;
        let certificate = self
            .certificates
            .process(ActivateSamlCertificate { guard, id })
            .await?;
        Ok(Response::new(convert::saml_certificate(certificate)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn cancel_saml_certificate_rotation(
        &self,
        request: Request<pb::CancelSamlCertificateRotationRequest>,
    ) -> Result<Response<pb::CancelSamlCertificateRotationResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let id = uuid(&request.get_ref().id)?;
        let guard = self.write(caller).await?;
        self.certificates
            .process(CancelSamlCertificateRotation { guard, id })
            .await?;
        Ok(Response::new(pb::CancelSamlCertificateRotationResponse {}))
    }
}
