//! `app.membership.api.InvitationService`.

use super::convert;
use super::role::{GroupGrantPredicate, OrganizationGrantPredicate};
use crate::entities::db::group::GroupId;
use crate::permissions::{ReadMembers, WriteMembers};
use crate::services::access::{Allowed, GroupObject, GroupSubjectObject, HolderObject};
use crate::services::group::GroupMemberWrite;
use crate::services::invitation::{
    CreateIndividualInvitation, CreatePublicInvitation, CreatedInvitation, InvitationId,
    InvitationService, InviteToGroup, ListInvitationTree, ListInvitations, PresetGroupGrant,
    PresetMembership, PresetOrganizationGrant, Presets, RevokeInvitation,
};
use crate::services::member::MemberId;
use crate::services::resolver::PermissionResolver;
use crate::utils::text::{VALID_DISPLAY_NAME, VALID_USERNAME};
use app_protobuf::membership::api as pb;
use app_protobuf::membership::api::create_invitation_request::Kind;
use app_protobuf::membership::api::invitation_service_server::InvitationService as InvitationApi;
use base::Error;
use base::rpc::convert::{primitive, uuid};
use base::rpc::guard;
use kanau::processor::Processor;
use rebac::{Caller, Organization, Subject};
use tonic::{Request, Response, Status};

/// Invitations and the invitation tree over gRPC.
#[derive(Clone)]
pub struct InvitationRpc {
    invitations: InvitationService,
    resolver: PermissionResolver,
}

impl InvitationRpc {
    pub const fn new(invitations: InvitationService, resolver: PermissionResolver) -> Self {
        Self {
            invitations,
            resolver,
        }
    }

    /// The presets of an individual invitation whose member gets the ID
    /// `member`, each proven as the call it stands for.
    async fn presets(
        &self,
        caller: &Caller,
        member: MemberId,
        individual: &pb::IndividualInvitation,
    ) -> Result<Presets, Error> {
        let invitee = Subject::Member(member.0);
        let mut presets = Presets::default();
        for preset in &individual.memberships {
            let object = GroupSubjectObject {
                group: convert::group_id(&preset.group_id)?,
                subject: invitee,
            };
            presets.memberships.push(PresetMembership {
                guard: guard::<_, GroupMemberWrite>(&self.resolver, caller.clone(), object).await?,
                window: convert::window(preset.window.as_ref())?,
            });
        }
        for preset in &individual.group_grants {
            let object = GroupSubjectObject {
                group: convert::group_id(&preset.group_id)?,
                subject: invitee,
            };
            presets.group_grants.push(PresetGroupGrant {
                guard: guard::<_, GroupGrantPredicate>(&self.resolver, caller.clone(), object)
                    .await?,
                role: convert::role_id(&preset.role_id)?,
                window: convert::window(preset.window.as_ref())?,
            });
        }
        for preset in &individual.organization_grants {
            let holder = HolderObject::Subject(invitee);
            presets.organization_grants.push(PresetOrganizationGrant {
                guard: guard::<_, OrganizationGrantPredicate>(
                    &self.resolver,
                    caller.clone(),
                    holder,
                )
                .await?,
                role: convert::role_id(&preset.role_id)?,
                window: convert::window(preset.window.as_ref())?,
            });
        }
        Ok(presets)
    }
}

fn created(created: CreatedInvitation) -> pb::CreateInvitationResponse {
    pb::CreateInvitationResponse {
        invitation: Some(convert::invitation(created.invitation)),
        token: created.token,
        link: created.link,
    }
}

#[tonic::async_trait]
impl InvitationApi for InvitationRpc {
    #[tracing::instrument(skip_all, err)]
    async fn create_invitation(
        &self,
        request: Request<pb::CreateInvitationRequest>,
    ) -> Result<Response<pb::CreateInvitationResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let expires_at = primitive(req.expires_at.as_ref().ok_or(Error::InvalidInput)?)?;
        let invitation = match req.kind.ok_or(Error::InvalidInput)? {
            Kind::Individual(individual) => {
                let member = MemberId::generate();
                let presets = self.presets(&caller, member, &individual).await?;
                let email = individual.email.map(convert::email).transpose()?;
                let username = individual
                    .username
                    .map(|name| convert::verified(&VALID_USERNAME, name))
                    .transpose()?;
                let display_name = individual
                    .display_name
                    .map(|name| convert::verified(&VALID_DISPLAY_NAME, name))
                    .transpose()?;
                let guard = guard::<_, Allowed<WriteMembers, Organization>>(
                    &self.resolver,
                    caller,
                    Organization,
                )
                .await?;
                self.invitations
                    .process(CreateIndividualInvitation {
                        guard,
                        member,
                        email,
                        username,
                        display_name,
                        presets,
                        expires_at,
                    })
                    .await?
            }
            Kind::Public(public) => {
                let group = GroupObject(GroupId(uuid(&public.group_id)?));
                let group =
                    guard::<_, InviteToGroup>(&self.resolver, caller.clone(), group).await?;
                let guard = guard::<_, Allowed<WriteMembers, Organization>>(
                    &self.resolver,
                    caller,
                    Organization,
                )
                .await?;
                self.invitations
                    .process(CreatePublicInvitation {
                        guard,
                        group,
                        max_uses: public.max_uses,
                        expires_at,
                    })
                    .await?
            }
        };
        Ok(Response::new(created(invitation)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_invitations(
        &self,
        request: Request<pb::ListInvitationsRequest>,
    ) -> Result<Response<pb::ListInvitationsResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let page = convert::page(request.get_ref().page.as_ref())?;
        let guard =
            guard::<_, Allowed<ReadMembers, Organization>>(&self.resolver, caller, Organization)
                .await?;
        let page = self
            .invitations
            .process(ListInvitations { guard, page })
            .await?;
        let next_page_token = convert::next_page_token(&page);
        Ok(Response::new(pb::ListInvitationsResponse {
            invitations: page.items.into_iter().map(convert::invitation).collect(),
            next_page_token,
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn revoke_invitation(
        &self,
        request: Request<pb::RevokeInvitationRequest>,
    ) -> Result<Response<()>, Status> {
        let caller = base::rpc::caller(&request)?;
        let invitation = InvitationId(uuid(&request.get_ref().invitation_id)?);
        let guard =
            guard::<_, Allowed<WriteMembers, Organization>>(&self.resolver, caller, Organization)
                .await?;
        self.invitations
            .process(RevokeInvitation { guard, invitation })
            .await?;
        Ok(Response::new(()))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_invitation_tree(
        &self,
        request: Request<pb::ListInvitationTreeRequest>,
    ) -> Result<Response<pb::ListInvitationTreeResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let page = convert::page(req.page.as_ref())?;
        let inviter = convert::optional_subject(req.inviter.as_ref())?;
        let invitee = convert::optional_uuid(req.invitee_member_id.as_deref())?.map(MemberId);
        let guard =
            guard::<_, Allowed<ReadMembers, Organization>>(&self.resolver, caller, Organization)
                .await?;
        let page = self
            .invitations
            .process(ListInvitationTree {
                guard,
                inviter,
                invitee,
                page,
            })
            .await?;
        let next_page_token = convert::next_page_token(&page);
        Ok(Response::new(pb::ListInvitationTreeResponse {
            edges: page
                .items
                .into_iter()
                .map(convert::invitation_edge)
                .collect(),
            next_page_token,
        }))
    }
}
