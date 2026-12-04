//! `app.auth.api.PasskeyService`.

use super::convert;
use crate::services::passkey::{
    FinishRegistration, ListPasskeys, PasskeyService, RemovePasskey, RenamePasskey,
    STEP_UP_MAX_AGE_SECS, StartRegistration,
};
use crate::utils::name::VALID_CREDENTIAL_NAME;
use app_protobuf::auth::api as pb;
use app_protobuf::auth::api::passkey_service_server::PasskeyService as PasskeyApi;
use base::Error;
use base::rpc::convert::uuid;
use base::rpc::guard;
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::services::access::MemberObject;
use membership::services::resolver::PermissionResolver;
use rebac::{AuthenticatedWithin, Caller, IsSelf, Subject};
use tonic::{Request, Response, Status};
use wakuwaku::proof::And;

type Res = PermissionResolver;
type SteppedUp = And<IsSelf<Res>, AuthenticatedWithin<Res, STEP_UP_MAX_AGE_SECS>>;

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

/// The calling member; `InvalidInput` for a service account, which has no
/// passkeys.
fn own(caller: &Caller) -> Result<MemberObject, Error> {
    match caller.subject() {
        Subject::Member(id) => Ok(MemberObject(MemberId(id))),
        Subject::ServiceAccount(_) => Err(Error::InvalidInput),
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
