//! `app.auth.api.PasswordService`.

use super::convert::{count, own};
use crate::services::SteppedUp;
use crate::services::password::{FindPasswordChange, PasswordService, SetMemberPassword};
use app_protobuf::auth::api as pb;
use app_protobuf::auth::api::password_service_server::PasswordService as PasswordApi;
use base::rpc::convert::timestamp;
use base::rpc::guard;
use kanau::processor::Processor;
use membership::services::resolver::PermissionResolver;
use rebac::IsSelf;
use tonic::{Request, Response, Status};

type Res = PermissionResolver;

/// The caller's password over gRPC.
#[derive(Clone)]
pub struct PasswordRpc {
    passwords: PasswordService,
    resolver: PermissionResolver,
}

impl PasswordRpc {
    pub const fn new(passwords: PasswordService, resolver: PermissionResolver) -> Self {
        Self {
            passwords,
            resolver,
        }
    }
}

#[tonic::async_trait]
impl PasswordApi for PasswordRpc {
    #[tracing::instrument(skip_all, err)]
    async fn set_password(
        &self,
        request: Request<pb::SetPasswordRequest>,
    ) -> Result<Response<pb::SetPasswordResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = own(&caller)?;
        let guard = guard::<_, SteppedUp>(&self.resolver, caller, member).await?;
        let ended = self
            .passwords
            .process(SetMemberPassword {
                guard,
                password: request.into_inner().password,
            })
            .await?;
        Ok(Response::new(pb::SetPasswordResponse {
            sessions_ended: count(ended),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn get_password(
        &self,
        request: Request<pb::GetPasswordRequest>,
    ) -> Result<Response<pb::GetPasswordResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = own(&caller)?;
        let guard = guard::<_, IsSelf<Res>>(&self.resolver, caller, member).await?;
        let changed_at = self.passwords.process(FindPasswordChange { guard }).await?;
        Ok(Response::new(pb::GetPasswordResponse {
            changed_at: changed_at.map(timestamp),
        }))
    }
}
