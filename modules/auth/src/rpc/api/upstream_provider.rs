//! `app.auth.api.UpstreamProviderService`.

use super::convert::{self, verified};
use crate::entities::db::upstream_provider::UpstreamProviderId;
use crate::permissions::{ReadUpstreamProviders, WriteUpstreamProviders};
use crate::services::upstream::provider::{
    CreateProvider, DeleteProvider, ListProviders, ProviderLocation, ReadProvidersGuard,
    UpdateProvider, UpstreamProviderService, WriteProvidersGuard,
};
use crate::utils::name::VALID_CREDENTIAL_NAME;
use crate::utils::upstream::{VALID_CLIENT_ID, VALID_CLIENT_SECRET, VALID_ISSUER};
use app_protobuf::auth::api as pb;
use app_protobuf::auth::api::upstream_provider_service_server::UpstreamProviderService as ProviderApi;
use base::Error;
use base::rpc::convert::uuid;
use base::rpc::guard;
use kanau::processor::Processor;
use membership::services::access::Allowed;
use membership::services::resolver::PermissionResolver;
use rebac::{Caller, Organization};
use tonic::{Request, Response, Status};

/// Upstream providers over gRPC, for administrators.
#[derive(Clone)]
pub struct UpstreamProviderRpc {
    providers: UpstreamProviderService,
    resolver: PermissionResolver,
}

impl UpstreamProviderRpc {
    pub const fn new(providers: UpstreamProviderService, resolver: PermissionResolver) -> Self {
        Self {
            providers,
            resolver,
        }
    }

    async fn read(&self, caller: Caller) -> Result<ReadProvidersGuard, Error> {
        guard::<_, Allowed<ReadUpstreamProviders, Organization>>(
            &self.resolver,
            caller,
            Organization,
        )
        .await
    }

    async fn write(&self, caller: Caller) -> Result<WriteProvidersGuard, Error> {
        guard::<_, Allowed<WriteUpstreamProviders, Organization>>(
            &self.resolver,
            caller,
            Organization,
        )
        .await
    }
}

/// Where a provider of the wire `kind` is; an issuer only with OIDC, and
/// always with it.
fn location(kind: i32, issuer: Option<String>) -> Result<ProviderLocation, Error> {
    let kind = pb::UpstreamProviderKind::try_from(kind).map_err(|_| Error::InvalidInput)?;
    Ok(match (kind, issuer) {
        (pb::UpstreamProviderKind::Oidc, Some(issuer)) => {
            ProviderLocation::Oidc(verified(&VALID_ISSUER, issuer)?)
        }
        (pb::UpstreamProviderKind::Google, None) => ProviderLocation::Google,
        (pb::UpstreamProviderKind::Github, None) => ProviderLocation::Github,
        (pb::UpstreamProviderKind::Discord, None) => ProviderLocation::Discord,
        _ => return Err(Error::InvalidInput),
    })
}

fn provider_id(text: &str) -> Result<UpstreamProviderId, Error> {
    uuid(text).map(UpstreamProviderId)
}

#[tonic::async_trait]
impl ProviderApi for UpstreamProviderRpc {
    #[tracing::instrument(skip_all, err)]
    async fn create_upstream_provider(
        &self,
        request: Request<pb::CreateUpstreamProviderRequest>,
    ) -> Result<Response<pb::UpstreamProvider>, Status> {
        let caller = base::rpc::caller(&request)?;
        let request = request.into_inner();
        let location = location(request.kind, request.issuer)?;
        let display_name = verified(&VALID_CREDENTIAL_NAME, request.display_name)?;
        let client_id = verified(&VALID_CLIENT_ID, request.client_id)?;
        let client_secret = verified(&VALID_CLIENT_SECRET, request.client_secret)?;
        let guard = self.write(caller).await?;
        let created = self
            .providers
            .process(CreateProvider {
                guard,
                location,
                display_name,
                client_id,
                client_secret,
                link_by_verified_email: request.link_by_verified_email,
                enabled: request.enabled,
            })
            .await?;
        Ok(Response::new(convert::upstream_provider(created)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_upstream_providers(
        &self,
        request: Request<pb::ListUpstreamProvidersRequest>,
    ) -> Result<Response<pb::ListUpstreamProvidersResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let guard = self.read(caller).await?;
        let providers = self.providers.process(ListProviders { guard }).await?;
        Ok(Response::new(pb::ListUpstreamProvidersResponse {
            providers: providers
                .into_iter()
                .map(convert::upstream_provider)
                .collect(),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn update_upstream_provider(
        &self,
        request: Request<pb::UpdateUpstreamProviderRequest>,
    ) -> Result<Response<pb::UpstreamProvider>, Status> {
        let caller = base::rpc::caller(&request)?;
        let request = request.into_inner();
        let id = provider_id(&request.id)?;
        let display_name = verified(&VALID_CREDENTIAL_NAME, request.display_name)?;
        let client_id = verified(&VALID_CLIENT_ID, request.client_id)?;
        let client_secret = request
            .client_secret
            .map(|secret| verified(&VALID_CLIENT_SECRET, secret))
            .transpose()?;
        let guard = self.write(caller).await?;
        let updated = self
            .providers
            .process(UpdateProvider {
                guard,
                id,
                display_name,
                client_id,
                client_secret,
                link_by_verified_email: request.link_by_verified_email,
                enabled: request.enabled,
            })
            .await?;
        Ok(Response::new(convert::upstream_provider(updated)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn delete_upstream_provider(
        &self,
        request: Request<pb::DeleteUpstreamProviderRequest>,
    ) -> Result<Response<pb::DeleteUpstreamProviderResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let id = provider_id(&request.get_ref().id)?;
        let guard = self.write(caller).await?;
        self.providers.process(DeleteProvider { guard, id }).await?;
        Ok(Response::new(pb::DeleteUpstreamProviderResponse {}))
    }
}
