//! `app.auth.api.EnrolmentLinkService`.

use crate::permissions::WriteEnrolmentLinks;
use crate::services::sign_in::{IssueEnrolmentLink, IssuedEnrolmentLink, SignInService};
use app_protobuf::auth::api as pb;
use app_protobuf::auth::api::enrolment_link_service_server::EnrolmentLinkService as EnrolmentLinkApi;
use base::rpc::convert::{timestamp, uuid};
use base::rpc::guard;
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::services::access::{Allowed, MemberObject};
use membership::services::resolver::PermissionResolver;
use tonic::{Request, Response, Status};

/// Enrolment links over gRPC, for administrators.
#[derive(Clone)]
pub struct EnrolmentLinkRpc {
    sign_in: SignInService,
    resolver: PermissionResolver,
}

impl EnrolmentLinkRpc {
    pub const fn new(sign_in: SignInService, resolver: PermissionResolver) -> Self {
        Self { sign_in, resolver }
    }
}

#[tonic::async_trait]
impl EnrolmentLinkApi for EnrolmentLinkRpc {
    #[tracing::instrument(skip_all, err)]
    async fn issue_enrolment_link(
        &self,
        request: Request<pb::IssueEnrolmentLinkRequest>,
    ) -> Result<Response<pb::IssueEnrolmentLinkResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = MemberId(uuid(&request.get_ref().member_id)?);
        let guard = guard::<_, Allowed<WriteEnrolmentLinks, MemberObject>>(
            &self.resolver,
            caller,
            MemberObject(member),
        )
        .await?;
        let IssuedEnrolmentLink { link, expires_at } =
            self.sign_in.process(IssueEnrolmentLink { guard }).await?;
        Ok(Response::new(pb::IssueEnrolmentLinkResponse {
            link,
            expires_at: Some(timestamp(expires_at)),
        }))
    }
}
