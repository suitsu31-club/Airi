//! `app.connection.api.SigningKeyService`.

use super::convert;
use crate::permissions::{ReadSigningKeys, WriteSigningKeys};
use crate::services::signing_key::{ListSigningKeys, SigningKeyService, StartSigningKeyRotation};
use app_protobuf::connection::api as pb;
use app_protobuf::connection::api::signing_key_service_server::SigningKeyService as SigningKeyApi;
use base::rpc::guard;
use kanau::processor::Processor;
use membership::services::access::Allowed;
use membership::services::resolver::PermissionResolver;
use rebac::Organization;
use tonic::{Request, Response, Status};

/// The signing keys over gRPC.
#[derive(Clone)]
pub struct SigningKeyRpc {
    keys: SigningKeyService,
    resolver: PermissionResolver,
}

impl SigningKeyRpc {
    pub const fn new(keys: SigningKeyService, resolver: PermissionResolver) -> Self {
        Self { keys, resolver }
    }
}

#[tonic::async_trait]
impl SigningKeyApi for SigningKeyRpc {
    #[tracing::instrument(skip_all, err)]
    async fn list_signing_keys(
        &self,
        request: Request<pb::ListSigningKeysRequest>,
    ) -> Result<Response<pb::ListSigningKeysResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let guard = guard::<_, Allowed<ReadSigningKeys, Organization>>(
            &self.resolver,
            caller,
            Organization,
        )
        .await?;
        let keys = self.keys.process(ListSigningKeys { guard }).await?;
        Ok(Response::new(pb::ListSigningKeysResponse {
            keys: keys.into_iter().map(convert::signing_key).collect(),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn rotate_signing_key(
        &self,
        request: Request<pb::RotateSigningKeyRequest>,
    ) -> Result<Response<pb::SigningKey>, Status> {
        let caller = base::rpc::caller(&request)?;
        let guard = guard::<_, Allowed<WriteSigningKeys, Organization>>(
            &self.resolver,
            caller,
            Organization,
        )
        .await?;
        let key = self.keys.process(StartSigningKeyRotation { guard }).await?;
        Ok(Response::new(convert::signing_key(key)))
    }
}
