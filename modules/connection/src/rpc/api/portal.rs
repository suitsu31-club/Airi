//! `app.connection.api.PortalService`.

use super::convert;
use crate::services::portal::{
    ListConsents, ListLaunchableApplications, OwnGuard, PortalService, RevokeConsent,
};
use app_protobuf::connection::api as pb;
use app_protobuf::connection::api::portal_service_server::PortalService as PortalApi;
use base::Error;
use base::rpc::guard;
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::services::access::MemberObject;
use membership::services::resolver::PermissionResolver;
use rebac::{Caller, IsSelf, Subject};
use tonic::{Request, Response, Status};

/// The caller's view of the applications over gRPC.
#[derive(Clone)]
pub struct PortalRpc {
    portal: PortalService,
    resolver: PermissionResolver,
}

impl PortalRpc {
    pub const fn new(portal: PortalService, resolver: PermissionResolver) -> Self {
        Self { portal, resolver }
    }

    /// The calling member; `InvalidInput` for a service account, which has
    /// no consents and launches nothing.
    async fn own(&self, caller: Caller) -> Result<OwnGuard, Error> {
        let member = match caller.subject() {
            Subject::Member(id) => MemberId(id),
            Subject::ServiceAccount(_) => return Err(Error::InvalidInput),
        };
        guard::<_, IsSelf<PermissionResolver>>(&self.resolver, caller, MemberObject(member)).await
    }
}

#[tonic::async_trait]
impl PortalApi for PortalRpc {
    #[tracing::instrument(skip_all, err)]
    async fn list_launchable_applications(
        &self,
        request: Request<pb::ListLaunchableApplicationsRequest>,
    ) -> Result<Response<pb::ListLaunchableApplicationsResponse>, Status> {
        let guard = self.own(base::rpc::caller(&request)?).await?;
        let applications = self
            .portal
            .process(ListLaunchableApplications { guard })
            .await?;
        Ok(Response::new(pb::ListLaunchableApplicationsResponse {
            applications: applications
                .into_iter()
                .map(convert::launchable_application)
                .collect(),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_consents(
        &self,
        request: Request<pb::ListConsentsRequest>,
    ) -> Result<Response<pb::ListConsentsResponse>, Status> {
        let guard = self.own(base::rpc::caller(&request)?).await?;
        let consents = self.portal.process(ListConsents { guard }).await?;
        Ok(Response::new(pb::ListConsentsResponse {
            consents: consents.into_iter().map(convert::consent).collect(),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn revoke_consent(
        &self,
        request: Request<pb::RevokeConsentRequest>,
    ) -> Result<Response<pb::RevokeConsentResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let application = convert::application_id(&request.get_ref().application_id)?;
        let guard = self.own(caller).await?;
        self.portal
            .process(RevokeConsent { guard, application })
            .await?;
        Ok(Response::new(pb::RevokeConsentResponse {}))
    }
}
