//! `app.membership.api.GroupService`.

use super::convert;
use crate::entities::db::group::GroupId;
use crate::permissions::{ReadGroups, WriteGroups};
use crate::services::access::{Allowed, GroupObject, GroupSubjectObject, SelfOr, SubjectObject};
use crate::services::group::{
    AddGroupMember, CreateGroup, DeleteGroup, FindGroupCandidate, GetGroup, GroupCandidateRead,
    GroupMemberWrite, GroupRead, GroupService, GroupWrite, ListGroupMembers, ListGroups,
    ListSubjectGroups, MoveGroup, ParentGuard, ReadParentGuard, RemoveGroupMember,
    SetGroupMembershipWindow, UpdateGroup,
};
use crate::services::resolver::PermissionResolver;
use crate::utils::text::{VALID_DISPLAY_NAME, VALID_GROUP_DESCRIPTION, VALID_USERNAME};
use app_protobuf::membership::api as pb;
use app_protobuf::membership::api::group_service_server::GroupService as GroupApi;
use base::Error;
use base::rpc::guard;
use kanau::processor::Processor;
use rebac::{Caller, Organization};
use tonic::{Request, Response, Status};

/// The group tree over gRPC.
#[derive(Clone)]
pub struct GroupRpc {
    groups: GroupService,
    resolver: PermissionResolver,
}

impl GroupRpc {
    pub const fn new(groups: GroupService, resolver: PermissionResolver) -> Self {
        Self { groups, resolver }
    }

    /// Where a group goes: the top level needs `membership.groups.write`, a
    /// parent needs write on it.
    async fn parent_guard(
        &self,
        caller: Caller,
        parent: Option<GroupId>,
    ) -> Result<ParentGuard, Error> {
        Ok(match parent {
            None => ParentGuard::TopLevel(
                guard::<_, Allowed<WriteGroups, Organization>>(
                    &self.resolver,
                    caller,
                    Organization,
                )
                .await?,
            ),
            Some(parent) => ParentGuard::Under(
                guard::<_, GroupWrite>(&self.resolver, caller, GroupObject(parent)).await?,
            ),
        })
    }

    /// The membership a request names, decoded.
    fn group_subject(
        group_id: &str,
        subject: Option<&pb::Subject>,
    ) -> Result<GroupSubjectObject, Error> {
        Ok(GroupSubjectObject {
            group: convert::group_id(group_id)?,
            subject: convert::subject(subject)?,
        })
    }
}

#[tonic::async_trait]
impl GroupApi for GroupRpc {
    #[tracing::instrument(skip_all, err)]
    async fn create_group(
        &self,
        request: Request<pb::CreateGroupRequest>,
    ) -> Result<Response<pb::Group>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let parent = convert::optional_uuid(req.parent_id.as_deref())?.map(GroupId);
        let slug = convert::verified(&VALID_USERNAME, req.slug)?;
        let name = convert::verified(&VALID_DISPLAY_NAME, req.name)?;
        let description = convert::verified(&VALID_GROUP_DESCRIPTION, req.description)?;
        let parent = self.parent_guard(caller, parent).await?;
        let group = self
            .groups
            .process(CreateGroup {
                parent,
                slug,
                name,
                description,
            })
            .await?;
        Ok(Response::new(convert::group(group)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn get_group(
        &self,
        request: Request<pb::GroupIdRequest>,
    ) -> Result<Response<pb::Group>, Status> {
        let caller = base::rpc::caller(&request)?;
        let id = convert::group_id(&request.get_ref().group_id)?;
        let guard = guard::<_, GroupRead>(&self.resolver, caller, GroupObject(id)).await?;
        let group = self.groups.process(GetGroup { guard }).await?;
        Ok(Response::new(convert::group(group)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_groups(
        &self,
        request: Request<pb::ListGroupsRequest>,
    ) -> Result<Response<pb::ListGroupsResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let parent = convert::optional_uuid(req.parent_id.as_deref())?.map(GroupId);
        let page = convert::page(req.page.as_ref())?;
        let parent = match parent {
            None => ReadParentGuard::TopLevel(
                guard::<_, Allowed<ReadGroups, Organization>>(&self.resolver, caller, Organization)
                    .await?,
            ),
            Some(parent) => ReadParentGuard::Under(
                guard::<_, GroupRead>(&self.resolver, caller, GroupObject(parent)).await?,
            ),
        };
        let page = self.groups.process(ListGroups { parent, page }).await?;
        let next_page_token = convert::next_page_token(&page);
        Ok(Response::new(pb::ListGroupsResponse {
            groups: page.items.into_iter().map(convert::group).collect(),
            next_page_token,
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn update_group(
        &self,
        request: Request<pb::UpdateGroupRequest>,
    ) -> Result<Response<pb::Group>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let id = convert::group_id(&req.group_id)?;
        let slug = req
            .slug
            .map(|slug| convert::verified(&VALID_USERNAME, slug))
            .transpose()?;
        let name = req
            .name
            .map(|name| convert::verified(&VALID_DISPLAY_NAME, name))
            .transpose()?;
        let description = req
            .description
            .map(|description| convert::verified(&VALID_GROUP_DESCRIPTION, description))
            .transpose()?;
        let guard = guard::<_, GroupWrite>(&self.resolver, caller, GroupObject(id)).await?;
        let group = self
            .groups
            .process(UpdateGroup {
                guard,
                slug,
                name,
                description,
                accepts_join_requests: req.accepts_join_requests,
            })
            .await?;
        Ok(Response::new(convert::group(group)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn move_group(
        &self,
        request: Request<pb::MoveGroupRequest>,
    ) -> Result<Response<pb::Group>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let id = convert::group_id(&req.group_id)?;
        let to = convert::optional_uuid(req.new_parent_id.as_deref())?.map(GroupId);
        let guard = guard::<_, GroupWrite>(&self.resolver, caller.clone(), GroupObject(id)).await?;
        let to = self.parent_guard(caller, to).await?;
        let group = self.groups.process(MoveGroup { guard, to }).await?;
        Ok(Response::new(convert::group(group)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn delete_group(
        &self,
        request: Request<pb::GroupIdRequest>,
    ) -> Result<Response<()>, Status> {
        let caller = base::rpc::caller(&request)?;
        let id = convert::group_id(&request.get_ref().group_id)?;
        let guard = guard::<_, GroupWrite>(&self.resolver, caller, GroupObject(id)).await?;
        self.groups.process(DeleteGroup { guard }).await?;
        Ok(Response::new(()))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_group_members(
        &self,
        request: Request<pb::ListGroupMembersRequest>,
    ) -> Result<Response<pb::ListGroupMembersResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let id = convert::group_id(&req.group_id)?;
        let page = convert::page(req.page.as_ref())?;
        let guard = guard::<_, GroupRead>(&self.resolver, caller, GroupObject(id)).await?;
        let page = self
            .groups
            .process(ListGroupMembers { guard, page })
            .await?;
        let next_page_token = convert::next_page_token(&page);
        Ok(Response::new(pb::ListGroupMembersResponse {
            memberships: page.items.into_iter().map(convert::membership).collect(),
            next_page_token,
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn add_group_member(
        &self,
        request: Request<pb::GroupMemberRequest>,
    ) -> Result<Response<pb::GroupMembership>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let object = Self::group_subject(&req.group_id, req.subject.as_ref())?;
        let window = convert::window(req.window.as_ref())?;
        let guard = guard::<_, GroupMemberWrite>(&self.resolver, caller, object).await?;
        let membership = self
            .groups
            .process(AddGroupMember { guard, window })
            .await?;
        Ok(Response::new(convert::membership(membership)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn set_group_membership_window(
        &self,
        request: Request<pb::GroupMemberRequest>,
    ) -> Result<Response<pb::GroupMembership>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let object = Self::group_subject(&req.group_id, req.subject.as_ref())?;
        let window = convert::window(req.window.as_ref())?;
        let guard = guard::<_, GroupMemberWrite>(&self.resolver, caller, object).await?;
        let membership = self
            .groups
            .process(SetGroupMembershipWindow { guard, window })
            .await?;
        Ok(Response::new(convert::membership(membership)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn remove_group_member(
        &self,
        request: Request<pb::RemoveGroupMemberRequest>,
    ) -> Result<Response<()>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let object = Self::group_subject(&req.group_id, req.subject.as_ref())?;
        let guard = guard::<_, GroupMemberWrite>(&self.resolver, caller, object).await?;
        self.groups.process(RemoveGroupMember { guard }).await?;
        Ok(Response::new(()))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_subject_groups(
        &self,
        request: Request<pb::ListSubjectGroupsRequest>,
    ) -> Result<Response<pb::ListSubjectGroupsResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let subject = convert::subject(request.get_ref().subject.as_ref())?;
        let guard = guard::<_, SelfOr<ReadGroups, SubjectObject>>(
            &self.resolver,
            caller,
            SubjectObject(subject),
        )
        .await?;
        let groups = self.groups.process(ListSubjectGroups { guard }).await?;
        Ok(Response::new(pb::ListSubjectGroupsResponse {
            direct: groups.direct.into_iter().map(convert::membership).collect(),
            effective_group_ids: groups
                .effective
                .into_iter()
                .map(|group| group.0.to_string())
                .collect(),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn find_group_candidate(
        &self,
        request: Request<pb::FindGroupCandidateRequest>,
    ) -> Result<Response<pb::GroupCandidate>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let id = convert::group_id(&req.group_id)?;
        let username = convert::verified(&VALID_USERNAME, req.username)?;
        let guard = guard::<_, GroupCandidateRead>(&self.resolver, caller, GroupObject(id)).await?;
        let member = self
            .groups
            .process(FindGroupCandidate { guard, username })
            .await?;
        Ok(Response::new(convert::group_candidate(member)))
    }
}
