//! `app.connection.api.ApplicationService`.

use super::convert;
use crate::permissions::{ReadApplications, WriteApplications};
use crate::services::application::{
    ApplicationService, CreateApplication, DeleteApplication, GetApplication, GetProviderInfo,
    ImportSamlMetadata, ListApplications, ReadApplicationsGuard, UpdateApplication,
    WriteApplicationsGuard,
};
use crate::services::client_secret::{ClientSecretService, RotateClientSecret};
use crate::services::spec::{ApplicationSpec, ProtocolSpec};
use app_protobuf::connection::api as pb;
use app_protobuf::connection::api::application_service_server::ApplicationService as ApplicationApi;
use base::Error;
use base::rpc::guard;
use kanau::processor::Processor;
use membership::services::access::Allowed;
use membership::services::resolver::PermissionResolver;
use rebac::{Caller, Organization};
use std::time::Duration;
use tonic::{Request, Response, Status};

/// Applications and their client secrets over gRPC.
#[derive(Clone)]
pub struct ApplicationRpc {
    applications: ApplicationService,
    secrets: ClientSecretService,
    resolver: PermissionResolver,
}

impl ApplicationRpc {
    pub const fn new(
        applications: ApplicationService,
        secrets: ClientSecretService,
        resolver: PermissionResolver,
    ) -> Self {
        Self {
            applications,
            secrets,
            resolver,
        }
    }

    async fn read(&self, caller: Caller) -> Result<ReadApplicationsGuard, Error> {
        guard::<_, Allowed<ReadApplications, Organization>>(&self.resolver, caller, Organization)
            .await
    }

    async fn write(&self, caller: Caller) -> Result<WriteApplicationsGuard, Error> {
        guard::<_, Allowed<WriteApplications, Organization>>(&self.resolver, caller, Organization)
            .await
    }
}

#[tonic::async_trait]
impl ApplicationApi for ApplicationRpc {
    #[tracing::instrument(skip_all, err)]
    async fn create_application(
        &self,
        request: Request<pb::CreateApplicationRequest>,
    ) -> Result<Response<pb::CreateApplicationResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let (client_type, protocol) = match req.settings.ok_or(Error::InvalidInput)? {
            pb::create_application_request::Settings::Oidc(oidc) => (
                Some(convert::client_type(req.client_type)?),
                ProtocolSpec::Oidc(convert::oidc_spec(oidc)?),
            ),
            pb::create_application_request::Settings::Proxy(proxy) => {
                (None, ProtocolSpec::Proxy(convert::proxy_spec(proxy)))
            }
            pb::create_application_request::Settings::Saml(saml) => {
                (None, ProtocolSpec::Saml(convert::saml_spec(saml)?))
            }
        };
        let spec = ApplicationSpec {
            name: req.name,
            icon_url: req.icon_url,
            launch_url: req.launch_url,
            protocol,
        };
        let guard = self.write(caller).await?;
        let created = self
            .applications
            .process(CreateApplication {
                guard,
                client_type,
                spec,
            })
            .await?;
        Ok(Response::new(pb::CreateApplicationResponse {
            application: Some(convert::application(created.application)),
            client_secret: created.client_secret,
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn get_application(
        &self,
        request: Request<pb::GetApplicationRequest>,
    ) -> Result<Response<pb::Application>, Status> {
        let caller = base::rpc::caller(&request)?;
        let id = convert::application_id(&request.get_ref().id)?;
        let guard = self.read(caller).await?;
        let view = self
            .applications
            .process(GetApplication { guard, id })
            .await?;
        Ok(Response::new(convert::application(view)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_applications(
        &self,
        request: Request<pb::ListApplicationsRequest>,
    ) -> Result<Response<pb::ListApplicationsResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let guard = self.read(caller).await?;
        let views = self
            .applications
            .process(ListApplications { guard })
            .await?;
        Ok(Response::new(pb::ListApplicationsResponse {
            applications: views.into_iter().map(convert::application).collect(),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn get_provider_info(
        &self,
        request: Request<pb::GetProviderInfoRequest>,
    ) -> Result<Response<pb::ProviderInfo>, Status> {
        let caller = base::rpc::caller(&request)?;
        let guard = self.read(caller).await?;
        let endpoints = self.applications.process(GetProviderInfo { guard }).await?;
        Ok(Response::new(convert::provider_info(endpoints)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn update_application(
        &self,
        request: Request<pb::UpdateApplicationRequest>,
    ) -> Result<Response<pb::Application>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let id = convert::application_id(&req.id)?;
        let protocol = match req.settings.ok_or(Error::InvalidInput)? {
            pb::update_application_request::Settings::Oidc(oidc) => {
                ProtocolSpec::Oidc(convert::oidc_spec(oidc)?)
            }
            pb::update_application_request::Settings::Proxy(proxy) => {
                ProtocolSpec::Proxy(convert::proxy_spec(proxy))
            }
            pb::update_application_request::Settings::Saml(saml) => {
                ProtocolSpec::Saml(convert::saml_spec(saml)?)
            }
        };
        let spec = ApplicationSpec {
            name: req.name,
            icon_url: req.icon_url,
            launch_url: req.launch_url,
            protocol,
        };
        let guard = self.write(caller).await?;
        let view = self
            .applications
            .process(UpdateApplication { guard, id, spec })
            .await?;
        Ok(Response::new(convert::application(view)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn import_saml_metadata(
        &self,
        request: Request<pb::ImportSamlMetadataRequest>,
    ) -> Result<Response<pb::SamlSettings>, Status> {
        let caller = base::rpc::caller(&request)?;
        let xml = request.into_inner().xml;
        let guard = self.write(caller).await?;
        let imported = self
            .applications
            .process(ImportSamlMetadata { guard, xml })
            .await?;
        Ok(Response::new(convert::imported_saml(imported)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn delete_application(
        &self,
        request: Request<pb::DeleteApplicationRequest>,
    ) -> Result<Response<pb::DeleteApplicationResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let id = convert::application_id(&request.get_ref().id)?;
        let guard = self.write(caller).await?;
        self.applications
            .process(DeleteApplication { guard, id })
            .await?;
        Ok(Response::new(pb::DeleteApplicationResponse {}))
    }

    #[tracing::instrument(skip_all, err)]
    async fn rotate_client_secret(
        &self,
        request: Request<pb::RotateClientSecretRequest>,
    ) -> Result<Response<pb::RotateClientSecretResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let application = convert::application_id(&req.application_id)?;
        let guard = self.write(caller).await?;
        let issued = self
            .secrets
            .process(RotateClientSecret {
                guard,
                application,
                overlap: Duration::from_secs(u64::from(req.overlap_secs)),
            })
            .await?;
        Ok(Response::new(pb::RotateClientSecretResponse {
            secret: Some(convert::client_secret(issued.secret)),
            client_secret: issued.value,
        }))
    }
}
