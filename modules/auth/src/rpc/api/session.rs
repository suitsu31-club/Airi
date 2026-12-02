//! `app.auth.api.SessionService`.

use super::convert;
use crate::permissions::{ReadSessions, WriteSessions};
use crate::services::session::{
    ListSessions, RevokeMemberSessions, RevokeOtherSessions, RevokeSession, SessionService,
};
use app_protobuf::auth::api as pb;
use app_protobuf::auth::api::session_service_server::SessionService as SessionApi;
use base::Error;
use base::rpc::convert::uuid;
use base::rpc::guard;
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::services::access::{Allowed, MemberObject, SelfOr};
use membership::services::resolver::PermissionResolver;
use rebac::{Caller, IsSelf, Subject};
use tonic::{Request, Response, Status};

/// A member's sessions over gRPC.
#[derive(Clone)]
pub struct SessionRpc {
    sessions: SessionService,
    resolver: PermissionResolver,
}

impl SessionRpc {
    pub const fn new(sessions: SessionService, resolver: PermissionResolver) -> Self {
        Self { sessions, resolver }
    }
}

/// The calling member; `InvalidInput` for a service account, which has no
/// sessions.
fn own(caller: &Caller) -> Result<MemberId, Error> {
    match caller.subject() {
        Subject::Member(id) => Ok(MemberId(id)),
        Subject::ServiceAccount(_) => Err(Error::InvalidInput),
    }
}

#[tonic::async_trait]
impl SessionApi for SessionRpc {
    #[tracing::instrument(skip_all, err)]
    async fn list_sessions(
        &self,
        request: Request<pb::ListSessionsRequest>,
    ) -> Result<Response<pb::ListSessionsResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = match request.get_ref().member_id.as_deref() {
            Some(id) if !id.is_empty() => MemberId(uuid(id)?),
            _ => own(&caller)?,
        };
        let current = caller.credential();
        let guard = guard::<_, SelfOr<ReadSessions, MemberObject>>(
            &self.resolver,
            caller,
            MemberObject(member),
        )
        .await?;
        let sessions = self.sessions.process(ListSessions { guard }).await?;
        Ok(Response::new(pb::ListSessionsResponse {
            sessions: sessions
                .into_iter()
                .map(|session| {
                    let is_current = session.id == current;
                    convert::session(session, is_current)
                })
                .collect(),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn revoke_session(
        &self,
        request: Request<pb::RevokeSessionRequest>,
    ) -> Result<Response<pb::RevokeSessionResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let session = uuid(&request.get_ref().session_id)?;
        let member = own(&caller)?;
        let guard =
            guard::<_, IsSelf<PermissionResolver>>(&self.resolver, caller, MemberObject(member))
                .await?;
        self.sessions
            .process(RevokeSession { guard, session })
            .await?;
        Ok(Response::new(pb::RevokeSessionResponse {}))
    }

    #[tracing::instrument(skip_all, err)]
    async fn revoke_other_sessions(
        &self,
        request: Request<pb::RevokeOtherSessionsRequest>,
    ) -> Result<Response<pb::RevokeOtherSessionsResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = own(&caller)?;
        let guard =
            guard::<_, IsSelf<PermissionResolver>>(&self.resolver, caller, MemberObject(member))
                .await?;
        let revoked = self.sessions.process(RevokeOtherSessions { guard }).await?;
        Ok(Response::new(pb::RevokeOtherSessionsResponse {
            revoked: convert::count(revoked),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn revoke_member_sessions(
        &self,
        request: Request<pb::RevokeMemberSessionsRequest>,
    ) -> Result<Response<pb::RevokeMemberSessionsResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = MemberId(uuid(&request.get_ref().member_id)?);
        let guard = guard::<_, Allowed<WriteSessions, MemberObject>>(
            &self.resolver,
            caller,
            MemberObject(member),
        )
        .await?;
        let revoked = self
            .sessions
            .process(RevokeMemberSessions { guard })
            .await?;
        Ok(Response::new(pb::RevokeMemberSessionsResponse {
            revoked: convert::count(revoked),
        }))
    }
}
