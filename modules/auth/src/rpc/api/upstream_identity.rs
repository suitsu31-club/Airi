//! `app.auth.api.UpstreamIdentityService`.

use super::convert::{self, own};
use crate::services::SteppedUp;
use crate::services::upstream::{ListUpstreamIdentities, UnlinkUpstreamIdentity, UpstreamService};
use app_protobuf::auth::api as pb;
use app_protobuf::auth::api::upstream_identity_service_server::UpstreamIdentityService as IdentityApi;
use base::rpc::convert::uuid;
use base::rpc::guard;
use kanau::processor::Processor;
use membership::services::resolver::PermissionResolver;
use rebac::IsSelf;
use tonic::{Request, Response, Status};

type Res = PermissionResolver;

/// The caller's linked upstream accounts over gRPC.
#[derive(Clone)]
pub struct UpstreamIdentityRpc {
    upstream: UpstreamService,
    resolver: PermissionResolver,
}

impl UpstreamIdentityRpc {
    pub const fn new(upstream: UpstreamService, resolver: PermissionResolver) -> Self {
        Self { upstream, resolver }
    }
}

#[tonic::async_trait]
impl IdentityApi for UpstreamIdentityRpc {
    #[tracing::instrument(skip_all, err)]
    async fn list_upstream_identities(
        &self,
        request: Request<pb::ListUpstreamIdentitiesRequest>,
    ) -> Result<Response<pb::ListUpstreamIdentitiesResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = own(&caller)?;
        let guard = guard::<_, IsSelf<Res>>(&self.resolver, caller, member).await?;
        let identities = self
            .upstream
            .process(ListUpstreamIdentities { guard })
            .await?;
        Ok(Response::new(pb::ListUpstreamIdentitiesResponse {
            identities: identities
                .into_iter()
                .map(convert::upstream_identity)
                .collect(),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn unlink_upstream_identity(
        &self,
        request: Request<pb::UnlinkUpstreamIdentityRequest>,
    ) -> Result<Response<pb::UnlinkUpstreamIdentityResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = own(&caller)?;
        let identity = uuid(&request.get_ref().identity_id)?;
        let guard = guard::<_, SteppedUp>(&self.resolver, caller, member).await?;
        self.upstream
            .process(UnlinkUpstreamIdentity { guard, identity })
            .await?;
        Ok(Response::new(pb::UnlinkUpstreamIdentityResponse {}))
    }
}
