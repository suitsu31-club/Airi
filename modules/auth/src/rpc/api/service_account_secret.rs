//! `app.auth.api.ServiceAccountSecretService`.

use super::convert;
use crate::permissions::{ReadServiceAccountSecrets, WriteServiceAccountSecrets};
use crate::services::secret::{
    CreateSecret, IssuedSecret, ListSecrets, RevokeSecret, RotateSecret,
    ServiceAccountSecretService,
};
use crate::utils::name::VALID_CREDENTIAL_NAME;
use app_protobuf::auth::api as pb;
use app_protobuf::auth::api::service_account_secret_service_server::ServiceAccountSecretService as SecretApi;
use base::Error;
use base::rpc::convert::{primitive, uuid};
use base::rpc::guard;
use kanau::processor::Processor;
use membership::entities::db::service_account::ServiceAccountId;
use membership::services::access::{Allowed, ServiceAccountObject};
use membership::services::resolver::PermissionResolver;
use std::time::Duration;
use tonic::{Request, Response, Status};

/// Service-account secrets over gRPC.
#[derive(Clone)]
pub struct ServiceAccountSecretRpc {
    secrets: ServiceAccountSecretService,
    resolver: PermissionResolver,
}

impl ServiceAccountSecretRpc {
    pub const fn new(secrets: ServiceAccountSecretService, resolver: PermissionResolver) -> Self {
        Self { secrets, resolver }
    }
}

fn account(text: &str) -> Result<ServiceAccountObject, Error> {
    uuid(text).map(|id| ServiceAccountObject(ServiceAccountId(id)))
}

fn issued(issued: IssuedSecret) -> pb::IssuedServiceAccountSecret {
    pb::IssuedServiceAccountSecret {
        secret: Some(convert::secret(issued.secret)),
        value: issued.value,
    }
}

type ReadGuard = Allowed<ReadServiceAccountSecrets, ServiceAccountObject>;
type WriteGuard = Allowed<WriteServiceAccountSecrets, ServiceAccountObject>;

#[tonic::async_trait]
impl SecretApi for ServiceAccountSecretRpc {
    #[tracing::instrument(skip_all, err)]
    async fn create_service_account_secret(
        &self,
        request: Request<pb::CreateServiceAccountSecretRequest>,
    ) -> Result<Response<pb::IssuedServiceAccountSecret>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let object = account(&req.service_account_id)?;
        let name = convert::verified(&VALID_CREDENTIAL_NAME, req.name)?;
        let expires_at = req.expires_at.as_ref().map(primitive).transpose()?;
        let guard = guard::<_, WriteGuard>(&self.resolver, caller, object).await?;
        let secret = self
            .secrets
            .process(CreateSecret {
                guard,
                name,
                expires_at,
            })
            .await?;
        Ok(Response::new(issued(secret)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_service_account_secrets(
        &self,
        request: Request<pb::ListServiceAccountSecretsRequest>,
    ) -> Result<Response<pb::ListServiceAccountSecretsResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let object = account(&request.get_ref().service_account_id)?;
        let guard = guard::<_, ReadGuard>(&self.resolver, caller, object).await?;
        let secrets = self.secrets.process(ListSecrets { guard }).await?;
        Ok(Response::new(pb::ListServiceAccountSecretsResponse {
            secrets: secrets.into_iter().map(convert::secret).collect(),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn rotate_service_account_secret(
        &self,
        request: Request<pb::RotateServiceAccountSecretRequest>,
    ) -> Result<Response<pb::IssuedServiceAccountSecret>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let object = account(&req.service_account_id)?;
        let secret = uuid(&req.secret_id)?;
        let expires_at = req.expires_at.as_ref().map(primitive).transpose()?;
        let guard = guard::<_, WriteGuard>(&self.resolver, caller, object).await?;
        let rotated = self
            .secrets
            .process(RotateSecret {
                guard,
                secret,
                overlap: Duration::from_secs(u64::from(req.overlap_seconds)),
                expires_at,
            })
            .await?;
        Ok(Response::new(issued(rotated)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn revoke_service_account_secret(
        &self,
        request: Request<pb::RevokeServiceAccountSecretRequest>,
    ) -> Result<Response<pb::RevokeServiceAccountSecretResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.get_ref();
        let object = account(&req.service_account_id)?;
        let secret = uuid(&req.secret_id)?;
        let guard = guard::<_, WriteGuard>(&self.resolver, caller, object).await?;
        self.secrets.process(RevokeSecret { guard, secret }).await?;
        Ok(Response::new(pb::RevokeServiceAccountSecretResponse {}))
    }
}
