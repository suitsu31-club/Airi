//! `app.membership.api.RoleService`.

use super::convert;
use super::convert::role_id;
use crate::entities::db::group::GroupId;
use crate::entities::db::role::RoleId;
use crate::permissions::{ReadGroup, ReadRoles, WriteGrants, WriteGroupGrants, WriteRoles};
use crate::services::access::{
    Allowed, GroupObject, GroupSubjectObject, HolderObject, OrgOrGroup, SelfOr, SubjectObject,
};
use crate::services::resolver::PermissionResolver;
use crate::services::role::{
    CreateRole, DeleteRole, GetEffectivePermissions, GetRole, GrantGroupRole,
    GrantOrganizationRole, GroupGrantGuard, GroupGrantsGuard, ListGrantableGroupRoles,
    ListGroupGrants, ListOrganizationGrants, ListPermissions, ListRoles, ListSubjectGrants,
    ReadRolesGuard, RevokeGroupRole, RevokeOrganizationRole, RoleService, SetGroupGrantWindow,
    SetOrganizationGrantWindow, UpdateRole, VALID_ROLE_NAME, WriteRolesGuard,
};
use app_protobuf::membership::api as pb;
use app_protobuf::membership::api::role_service_server::RoleService as RoleApi;
use base::Error;
use base::rpc::guard;
use kanau::processor::Processor;
use rebac::{Caller, Organization};
use tonic::{Request, Response, Status};

/// Roles, grants and effective permissions over gRPC.
#[derive(Clone)]
pub struct RoleRpc {
    roles: RoleService,
    resolver: PermissionResolver,
}

/// The holder of an organization grant, from any of the requests' `holder`
/// oneofs (`None` when unset).
macro_rules! holder {
    ($holder:expr, $oneof:ident) => {{
        match $holder {
            Some(pb::$oneof::Holder::Subject(subject)) => {
                Some(convert::subject(Some(subject)).map(HolderObject::Subject))
            }
            Some(pb::$oneof::Holder::GroupId(group)) => {
                Some(convert::group_id(group).map(HolderObject::Group))
            }
            None => None,
        }
        .transpose()
    }};
}

pub(super) type OrganizationGrantPredicate = Allowed<WriteGrants, HolderObject>;
pub(super) type GroupGrantPredicate = OrgOrGroup<WriteGrants, WriteGroupGrants, GroupSubjectObject>;

impl RoleRpc {
    pub const fn new(roles: RoleService, resolver: PermissionResolver) -> Self {
        Self { roles, resolver }
    }

    async fn read_roles(&self, caller: Caller) -> Result<ReadRolesGuard, Error> {
        guard::<_, Allowed<ReadRoles, Organization>>(&self.resolver, caller, Organization).await
    }

    async fn write_roles(&self, caller: Caller) -> Result<WriteRolesGuard, Error> {
        guard::<_, Allowed<WriteRoles, Organization>>(&self.resolver, caller, Organization).await
    }

    async fn group_grant(
        &self,
        caller: Caller,
        group_id: &str,
        subject: Option<&pb::Subject>,
    ) -> Result<GroupGrantGuard, Error> {
        let object = GroupSubjectObject {
            group: convert::group_id(group_id)?,
            subject: convert::subject(subject)?,
        };
        guard::<_, GroupGrantPredicate>(&self.resolver, caller, object).await
    }
}

#[tonic::async_trait]
impl RoleApi for RoleRpc {
    #[tracing::instrument(skip_all, err)]
    async fn list_permissions(
        &self,
        request: Request<pb::ListPermissionsRequest>,
    ) -> Result<Response<pb::ListPermissionsResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let guard = self.read_roles(caller).await?;
        let permissions = self.roles.process(ListPermissions { guard }).await?;
        Ok(Response::new(pb::ListPermissionsResponse {
            permissions: permissions.into_iter().map(convert::permission).collect(),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_roles(
        &self,
        request: Request<pb::ListRolesRequest>,
    ) -> Result<Response<pb::ListRolesResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let guard = self.read_roles(caller).await?;
        let roles = self.roles.process(ListRoles { guard }).await?;
        Ok(Response::new(pb::ListRolesResponse {
            roles: roles.into_iter().map(convert::role).collect(),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn get_role(
        &self,
        request: Request<pb::RoleIdRequest>,
    ) -> Result<Response<pb::Role>, Status> {
        let caller = base::rpc::caller(&request)?;
        let role = role_id(&request.get_ref().role_id)?;
        let guard = self.read_roles(caller).await?;
        let role = self.roles.process(GetRole { guard, role }).await?;
        Ok(Response::new(convert::role(role)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn create_role(
        &self,
        request: Request<pb::CreateRoleRequest>,
    ) -> Result<Response<pb::Role>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let scope = convert::scope(req.scope)?;
        let name = convert::verified(&VALID_ROLE_NAME, req.name)?;
        let guard = self.write_roles(caller).await?;
        let role = self
            .roles
            .process(CreateRole {
                guard,
                scope,
                name,
                description: req.description,
                permissions: req.permissions,
            })
            .await?;
        Ok(Response::new(convert::role(role)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn update_role(
        &self,
        request: Request<pb::UpdateRoleRequest>,
    ) -> Result<Response<pb::Role>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let role = role_id(&req.role_id)?;
        let name = convert::verified(&VALID_ROLE_NAME, req.name)?;
        let guard = self.write_roles(caller).await?;
        let role = self
            .roles
            .process(UpdateRole {
                guard,
                role,
                name,
                description: req.description,
                permissions: req.permissions,
            })
            .await?;
        Ok(Response::new(convert::role(role)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn delete_role(
        &self,
        request: Request<pb::RoleIdRequest>,
    ) -> Result<Response<()>, Status> {
        let caller = base::rpc::caller(&request)?;
        let role = role_id(&request.get_ref().role_id)?;
        let guard = self.write_roles(caller).await?;
        self.roles.process(DeleteRole { guard, role }).await?;
        Ok(Response::new(()))
    }

    #[tracing::instrument(skip_all, err)]
    async fn grant_organization_role(
        &self,
        request: Request<pb::OrganizationGrantRequest>,
    ) -> Result<Response<pb::OrganizationGrant>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let role = role_id(&req.role_id)?;
        let holder =
            holder!(&req.holder, organization_grant_request)?.ok_or(Error::InvalidInput)?;
        let window = convert::window(req.window.as_ref())?;
        let guard = guard::<_, OrganizationGrantPredicate>(&self.resolver, caller, holder).await?;
        let grant = self
            .roles
            .process(GrantOrganizationRole {
                guard,
                role,
                window,
            })
            .await?;
        Ok(Response::new(convert::organization_grant(grant)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn set_organization_grant_window(
        &self,
        request: Request<pb::OrganizationGrantRequest>,
    ) -> Result<Response<pb::OrganizationGrant>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let role = role_id(&req.role_id)?;
        let holder =
            holder!(&req.holder, organization_grant_request)?.ok_or(Error::InvalidInput)?;
        let window = convert::window(req.window.as_ref())?;
        let guard = guard::<_, OrganizationGrantPredicate>(&self.resolver, caller, holder).await?;
        let grant = self
            .roles
            .process(SetOrganizationGrantWindow {
                guard,
                role,
                window,
            })
            .await?;
        Ok(Response::new(convert::organization_grant(grant)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn revoke_organization_role(
        &self,
        request: Request<pb::RevokeOrganizationRoleRequest>,
    ) -> Result<Response<()>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let role = role_id(&req.role_id)?;
        let holder =
            holder!(&req.holder, revoke_organization_role_request)?.ok_or(Error::InvalidInput)?;
        let guard = guard::<_, OrganizationGrantPredicate>(&self.resolver, caller, holder).await?;
        self.roles
            .process(RevokeOrganizationRole { guard, role })
            .await?;
        Ok(Response::new(()))
    }

    #[tracing::instrument(skip_all, err)]
    async fn grant_group_role(
        &self,
        request: Request<pb::GroupGrantRequest>,
    ) -> Result<Response<pb::GroupGrant>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let role = role_id(&req.role_id)?;
        let window = convert::window(req.window.as_ref())?;
        let guard = self
            .group_grant(caller, &req.group_id, req.subject.as_ref())
            .await?;
        let grant = self
            .roles
            .process(GrantGroupRole {
                guard,
                role,
                window,
            })
            .await?;
        Ok(Response::new(convert::group_grant(grant)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn set_group_grant_window(
        &self,
        request: Request<pb::GroupGrantRequest>,
    ) -> Result<Response<pb::GroupGrant>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let role = role_id(&req.role_id)?;
        let window = convert::window(req.window.as_ref())?;
        let guard = self
            .group_grant(caller, &req.group_id, req.subject.as_ref())
            .await?;
        let grant = self
            .roles
            .process(SetGroupGrantWindow {
                guard,
                role,
                window,
            })
            .await?;
        Ok(Response::new(convert::group_grant(grant)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn revoke_group_role(
        &self,
        request: Request<pb::RevokeGroupRoleRequest>,
    ) -> Result<Response<()>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let role = role_id(&req.role_id)?;
        let guard = self
            .group_grant(caller, &req.group_id, req.subject.as_ref())
            .await?;
        self.roles.process(RevokeGroupRole { guard, role }).await?;
        Ok(Response::new(()))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_organization_grants(
        &self,
        request: Request<pb::ListOrganizationGrantsRequest>,
    ) -> Result<Response<pb::ListOrganizationGrantsResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let role = convert::optional_uuid(req.role_id.as_deref())?.map(RoleId);
        let holder = holder!(&req.holder, list_organization_grants_request)?;
        let page = convert::page(req.page.as_ref())?;
        let guard = self.read_roles(caller).await?;
        let page = self
            .roles
            .process(ListOrganizationGrants {
                guard,
                role,
                holder,
                page,
            })
            .await?;
        let next_page_token = convert::next_page_token(&page);
        Ok(Response::new(pb::ListOrganizationGrantsResponse {
            grants: page
                .items
                .into_iter()
                .map(convert::organization_grant)
                .collect(),
            next_page_token,
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_group_grants(
        &self,
        request: Request<pb::ListGroupGrantsRequest>,
    ) -> Result<Response<pb::ListGroupGrantsResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let group = convert::optional_uuid(req.group_id.as_deref())?.map(GroupId);
        let subject = convert::optional_subject(req.subject.as_ref())?;
        let page = convert::page(req.page.as_ref())?;
        let guard = match group {
            Some(group) => GroupGrantsGuard::Group(
                guard::<_, OrgOrGroup<ReadRoles, ReadGroup, GroupObject>>(
                    &self.resolver,
                    caller,
                    GroupObject(group),
                )
                .await?,
            ),
            None => GroupGrantsGuard::Organization(self.read_roles(caller).await?),
        };
        let page = self
            .roles
            .process(ListGroupGrants {
                guard,
                subject,
                page,
            })
            .await?;
        let next_page_token = convert::next_page_token(&page);
        Ok(Response::new(pb::ListGroupGrantsResponse {
            grants: page.items.into_iter().map(convert::group_grant).collect(),
            next_page_token,
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn get_effective_permissions(
        &self,
        request: Request<pb::GetEffectivePermissionsRequest>,
    ) -> Result<Response<pb::EffectivePermissions>, Status> {
        let caller = base::rpc::caller(&request)?;
        let subject = convert::subject(request.get_ref().subject.as_ref())?;
        let guard = guard::<_, SelfOr<ReadRoles, SubjectObject>>(
            &self.resolver,
            caller,
            SubjectObject(subject),
        )
        .await?;
        let view = self
            .roles
            .process(GetEffectivePermissions { guard })
            .await?;
        Ok(Response::new(convert::effective_permissions(view)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_subject_grants(
        &self,
        request: Request<pb::ListSubjectGrantsRequest>,
    ) -> Result<Response<pb::ListSubjectGrantsResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let subject = convert::subject(request.get_ref().subject.as_ref())?;
        let guard = guard::<_, SelfOr<ReadRoles, SubjectObject>>(
            &self.resolver,
            caller,
            SubjectObject(subject),
        )
        .await?;
        let view = self.roles.process(ListSubjectGrants { guard }).await?;
        Ok(Response::new(pb::ListSubjectGrantsResponse {
            organization_grants: view
                .organization
                .into_iter()
                .map(convert::organization_grant)
                .collect(),
            group_grants: view.group.into_iter().map(convert::group_grant).collect(),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_grantable_group_roles(
        &self,
        request: Request<pb::ListGrantableGroupRolesRequest>,
    ) -> Result<Response<pb::ListRolesResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let group = convert::group_id(&request.get_ref().group_id)?;
        let guard = guard::<_, OrgOrGroup<WriteGrants, WriteGroupGrants, GroupObject>>(
            &self.resolver,
            caller,
            GroupObject(group),
        )
        .await?;
        let roles = self
            .roles
            .process(ListGrantableGroupRoles { guard })
            .await?;
        Ok(Response::new(pb::ListRolesResponse {
            roles: roles.into_iter().map(convert::role).collect(),
        }))
    }
}
