//! `app.auth.api.PasskeyService`.

use super::convert::{self, own};
use crate::services::SteppedUp;
use crate::services::passkey::{
    FinishRegistration, ListPasskeys, PasskeyService, RemovePasskey, RenamePasskey,
    StartRegistration,
};
use crate::utils::name::VALID_CREDENTIAL_NAME;
use app_protobuf::auth::api as pb;
use app_protobuf::auth::api::passkey_service_server::PasskeyService as PasskeyApi;
use base::rpc::convert::uuid;
use base::rpc::guard;
use kanau::processor::Processor;
use membership::services::resolver::PermissionResolver;
use rebac::IsSelf;
use tonic::{Request, Response, Status};

type Res = PermissionResolver;

/// The caller's passkeys over gRPC.
#[derive(Clone)]
pub struct PasskeyRpc {
    passkeys: PasskeyService,
    resolver: PermissionResolver,
}

impl PasskeyRpc {
    pub const fn new(passkeys: PasskeyService, resolver: PermissionResolver) -> Self {
        Self { passkeys, resolver }
    }
}
#[tonic::async_trait]
impl PasskeyApi for PasskeyRpc {
    #[tracing::instrument(skip_all, err)]
    async fn start_passkey_registration(
        &self,
        request: Request<pb::StartPasskeyRegistrationRequest>,
    ) -> Result<Response<pb::StartPasskeyRegistrationResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = own(&caller)?;
        let guard = guard::<_, SteppedUp>(&self.resolver, caller, member).await?;
        let options = self.passkeys.process(StartRegistration { guard }).await?;
        Ok(Response::new(pb::StartPasskeyRegistrationResponse {
            options,
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn finish_passkey_registration(
        &self,
        request: Request<pb::FinishPasskeyRegistrationRequest>,
    ) -> Result<Response<pb::Passkey>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = own(&caller)?;
        let request = request.into_inner();
        let name = convert::verified(&VALID_CREDENTIAL_NAME, request.name)?;
        let guard = guard::<_, SteppedUp>(&self.resolver, caller, member).await?;
        let passkey = self
            .passkeys
            .process(FinishRegistration {
                guard,
                name,
                credential: request.credential,
            })
            .await?;
        Ok(Response::new(convert::passkey(passkey)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_passkeys(
        &self,
        request: Request<pb::ListPasskeysRequest>,
    ) -> Result<Response<pb::ListPasskeysResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = own(&caller)?;
        let guard = guard::<_, IsSelf<Res>>(&self.resolver, caller, member).await?;
        let passkeys = self.passkeys.process(ListPasskeys { guard }).await?;
        Ok(Response::new(pb::ListPasskeysResponse {
            passkeys: passkeys.into_iter().map(convert::passkey).collect(),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn rename_passkey(
        &self,
        request: Request<pb::RenamePasskeyRequest>,
    ) -> Result<Response<pb::Passkey>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = own(&caller)?;
        let request = request.into_inner();
        let passkey = uuid(&request.passkey_id)?;
        let name = convert::verified(&VALID_CREDENTIAL_NAME, request.name)?;
        let guard = guard::<_, IsSelf<Res>>(&self.resolver, caller, member).await?;
        let renamed = self
            .passkeys
            .process(RenamePasskey {
                guard,
                passkey,
                name,
            })
            .await?;
        Ok(Response::new(convert::passkey(renamed)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn delete_passkey(
        &self,
        request: Request<pb::DeletePasskeyRequest>,
    ) -> Result<Response<pb::DeletePasskeyResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = own(&caller)?;
        let passkey = uuid(&request.get_ref().passkey_id)?;
        let guard = guard::<_, SteppedUp>(&self.resolver, caller, member).await?;
        self.passkeys
            .process(RemovePasskey { guard, passkey })
            .await?;
        Ok(Response::new(pb::DeletePasskeyResponse {}))
    }
}
