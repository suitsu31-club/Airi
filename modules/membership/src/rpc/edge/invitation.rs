//! `app.membership.edge.InvitationService`.

use crate::rpc::api::convert::invitation_kind_proto;
use crate::services::invitation::{InspectInvitation, InvitationService, RedeemInvitation};
use app_protobuf::membership::edge as pb;
use app_protobuf::membership::edge::invitation_service_server::InvitationService as InvitationEdgeApi;
use base::rpc::convert::timestamp;
use base::rpc::edge::client;
use kanau::processor::Processor;
use std::net::IpAddr;
use tonic::{Request, Response, Status};

/// Accepting invitations over gRPC, for the web server.
#[derive(Clone)]
pub struct InvitationEdgeRpc {
    invitations: InvitationService,
}

impl InvitationEdgeRpc {
    pub const fn new(invitations: InvitationService) -> Self {
        Self { invitations }
    }
}

/// The address of the visitor the call is made for. Attempts are limited
/// by it, so a call without one is `INVALID_ARGUMENT`.
fn client_ip<T>(request: &Request<T>) -> Result<IpAddr, Status> {
    client(request)?
        .ip
        .ok_or_else(|| Status::invalid_argument("x-client-ip is required"))
}

#[tonic::async_trait]
impl InvitationEdgeApi for InvitationEdgeRpc {
    #[tracing::instrument(skip_all)]
    async fn inspect_invitation(
        &self,
        request: Request<pb::InspectInvitationRequest>,
    ) -> Result<Response<pb::InspectInvitationResponse>, Status> {
        let ip = client_ip(&request)?;
        let preview = self
            .invitations
            .process(InspectInvitation {
                token: request.into_inner().token,
                ip,
            })
            .await?;
        Ok(Response::new(pb::InspectInvitationResponse {
            kind: invitation_kind_proto(preview.kind).into(),
            inviter_name: preview.inviter_name,
            group_name: preview.group_name,
            username: preview.username,
            display_name: preview.display_name,
            expires_at: Some(timestamp(preview.expires_at)),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn redeem_invitation(
        &self,
        request: Request<pb::RedeemInvitationRequest>,
    ) -> Result<Response<pb::RedeemInvitationResponse>, Status> {
        let ip = client_ip(&request)?;
        let redeemed = self
            .invitations
            .process(RedeemInvitation {
                token: request.into_inner().token,
                ip,
            })
            .await?;
        Ok(Response::new(pb::RedeemInvitationResponse {
            member_id: redeemed.member.0.to_string(),
            username: redeemed.username,
            display_name: redeemed.display_name,
        }))
    }
}
