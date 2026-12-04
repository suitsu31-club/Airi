//! `app.membership.api.JoinRequestService`.

use super::convert;
use crate::permissions::ReadGroups;
use crate::services::access::{GroupObject, GroupSubjectObject, MemberObject, SelfOr};
use crate::services::group::GroupMemberWrite;
use crate::services::join_request::{
    ApproveJoinRequest, JoinRequestService, JoinRequestView, ListGroupJoinRequests,
    ListJoinableGroups, ListMemberJoinRequests, MemberSelf, RejectJoinRequest, ReviewJoinRequests,
    SubmitJoinRequest,
};
use crate::services::member::MemberId;
use crate::services::page::Page;
use crate::services::resolver::PermissionResolver;
use app_protobuf::membership::api as pb;
use app_protobuf::membership::api::join_request_service_server::JoinRequestService as JoinRequestApi;
use base::Error;
use base::rpc::guard;
use kanau::processor::Processor;
use rebac::{Caller, IsSelf, Subject};
use tonic::{Request, Response, Status};

/// Join requests over gRPC.
#[derive(Clone)]
pub struct JoinRequestRpc {
    requests: JoinRequestService,
    resolver: PermissionResolver,
}

impl JoinRequestRpc {
    pub const fn new(requests: JoinRequestService, resolver: PermissionResolver) -> Self {
        Self { requests, resolver }
    }

    /// The caller acting as the member it is; `PERMISSION_DENIED` for a
    /// service account.
    async fn member_self(&self, caller: Caller) -> Result<MemberSelf, Error> {
        let Subject::Member(id) = caller.subject() else {
            return Err(Error::PermissionsDenied);
        };
        guard::<_, IsSelf<PermissionResolver>>(&self.resolver, caller, MemberObject(MemberId(id)))
            .await
    }
}

fn requests(page: Page<JoinRequestView>) -> pb::ListJoinRequestsResponse {
    let next_page_token = convert::next_page_token(&page);
    pb::ListJoinRequestsResponse {
        requests: page.items.into_iter().map(convert::join_request).collect(),
        next_page_token,
    }
}

#[tonic::async_trait]
impl JoinRequestApi for JoinRequestRpc {
    #[tracing::instrument(skip_all, err)]
    async fn list_joinable_groups(
        &self,
        request: Request<pb::ListJoinableGroupsRequest>,
    ) -> Result<Response<pb::ListJoinableGroupsResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let page = convert::page(request.get_ref().page.as_ref())?;
        let guard = self.member_self(caller).await?;
        let page = self
            .requests
            .process(ListJoinableGroups { guard, page })
            .await?;
        let next_page_token = convert::next_page_token(&page);
        Ok(Response::new(pb::ListJoinableGroupsResponse {
            groups: page.items.into_iter().map(convert::group).collect(),
            next_page_token,
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn submit_join_request(
        &self,
        request: Request<pb::SubmitJoinRequestRequest>,
    ) -> Result<Response<pb::JoinRequest>, Status> {
        let caller = base::rpc::caller(&request)?;
        let group = convert::group_id(&request.get_ref().group_id)?;
        let guard = self.member_self(caller).await?;
        let submitted = self
            .requests
            .process(SubmitJoinRequest { guard, group })
            .await?;
        Ok(Response::new(convert::join_request(submitted)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_member_join_requests(
        &self,
        request: Request<pb::ListMemberJoinRequestsRequest>,
    ) -> Result<Response<pb::ListJoinRequestsResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.get_ref();
        let member = convert::member_id(&req.member_id)?;
        let page = convert::page(req.page.as_ref())?;
        let guard = guard::<_, SelfOr<ReadGroups, MemberObject>>(
            &self.resolver,
            caller,
            MemberObject(member),
        )
        .await?;
        let page = self
            .requests
            .process(ListMemberJoinRequests { guard, page })
            .await?;
        Ok(Response::new(requests(page)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_group_join_requests(
        &self,
        request: Request<pb::ListGroupJoinRequestsRequest>,
    ) -> Result<Response<pb::ListJoinRequestsResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.get_ref();
        let group = convert::group_id(&req.group_id)?;
        let page = convert::page(req.page.as_ref())?;
        let guard =
            guard::<_, ReviewJoinRequests>(&self.resolver, caller, GroupObject(group)).await?;
        let page = self
            .requests
            .process(ListGroupJoinRequests { guard, page })
            .await?;
        Ok(Response::new(requests(page)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn approve_join_request(
        &self,
        request: Request<pb::ApproveJoinRequestRequest>,
    ) -> Result<Response<pb::JoinRequest>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.get_ref();
        let object = GroupSubjectObject {
            group: convert::group_id(&req.group_id)?,
            subject: Subject::Member(convert::member_id(&req.member_id)?.0),
        };
        let window = convert::window(req.window.as_ref())?;
        let guard = guard::<_, GroupMemberWrite>(&self.resolver, caller, object).await?;
        let approved = self
            .requests
            .process(ApproveJoinRequest { guard, window })
            .await?;
        Ok(Response::new(convert::join_request(approved)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn reject_join_request(
        &self,
        request: Request<pb::RejectJoinRequestRequest>,
    ) -> Result<Response<pb::JoinRequest>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.get_ref();
        let group = convert::group_id(&req.group_id)?;
        let member = convert::member_id(&req.member_id)?;
        let guard =
            guard::<_, ReviewJoinRequests>(&self.resolver, caller, GroupObject(group)).await?;
        let rejected = self
            .requests
            .process(RejectJoinRequest { guard, member })
            .await?;
        Ok(Response::new(convert::join_request(rejected)))
    }
}
