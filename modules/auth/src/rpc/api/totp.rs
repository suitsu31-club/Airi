//! `app.auth.api.TotpService`.

use super::convert::{count, own};
use crate::services::SteppedUp;
use crate::services::totp::{
    ConfirmTotpEnrolment, FindSecondFactors, RegenerateRecoveryCodes, RemoveTotp,
    StartTotpEnrolment, TotpEnrolment, TotpService,
};
use app_protobuf::auth::api as pb;
use app_protobuf::auth::api::totp_service_server::TotpService as TotpApi;
use base::rpc::convert::timestamp;
use base::rpc::guard;
use kanau::processor::Processor;
use membership::services::resolver::PermissionResolver;
use rebac::IsSelf;
use tonic::{Request, Response, Status};

type Res = PermissionResolver;

/// The caller's TOTP authenticator and recovery codes over gRPC.
#[derive(Clone)]
pub struct TotpRpc {
    totp: TotpService,
    resolver: PermissionResolver,
}

impl TotpRpc {
    pub const fn new(totp: TotpService, resolver: PermissionResolver) -> Self {
        Self { totp, resolver }
    }
}

#[tonic::async_trait]
impl TotpApi for TotpRpc {
    #[tracing::instrument(skip_all, err)]
    async fn start_totp_enrolment(
        &self,
        request: Request<pb::StartTotpEnrolmentRequest>,
    ) -> Result<Response<pb::StartTotpEnrolmentResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = own(&caller)?;
        let guard = guard::<_, SteppedUp>(&self.resolver, caller, member).await?;
        let TotpEnrolment { uri, secret } = self.totp.process(StartTotpEnrolment { guard }).await?;
        Ok(Response::new(pb::StartTotpEnrolmentResponse {
            uri,
            secret,
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn confirm_totp_enrolment(
        &self,
        request: Request<pb::ConfirmTotpEnrolmentRequest>,
    ) -> Result<Response<pb::ConfirmTotpEnrolmentResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = own(&caller)?;
        let guard = guard::<_, SteppedUp>(&self.resolver, caller, member).await?;
        let recovery_codes = self
            .totp
            .process(ConfirmTotpEnrolment {
                guard,
                code: request.into_inner().code,
            })
            .await?;
        Ok(Response::new(pb::ConfirmTotpEnrolmentResponse {
            recovery_codes,
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn delete_totp(
        &self,
        request: Request<pb::DeleteTotpRequest>,
    ) -> Result<Response<pb::DeleteTotpResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = own(&caller)?;
        let guard = guard::<_, SteppedUp>(&self.resolver, caller, member).await?;
        self.totp.process(RemoveTotp { guard }).await?;
        Ok(Response::new(pb::DeleteTotpResponse {}))
    }

    #[tracing::instrument(skip_all, err)]
    async fn regenerate_recovery_codes(
        &self,
        request: Request<pb::RegenerateRecoveryCodesRequest>,
    ) -> Result<Response<pb::RegenerateRecoveryCodesResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = own(&caller)?;
        let guard = guard::<_, SteppedUp>(&self.resolver, caller, member).await?;
        let recovery_codes = self.totp.process(RegenerateRecoveryCodes { guard }).await?;
        Ok(Response::new(pb::RegenerateRecoveryCodesResponse {
            recovery_codes,
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn get_second_factors(
        &self,
        request: Request<pb::GetSecondFactorsRequest>,
    ) -> Result<Response<pb::GetSecondFactorsResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = own(&caller)?;
        let guard = guard::<_, IsSelf<Res>>(&self.resolver, caller, member).await?;
        let factors = self.totp.process(FindSecondFactors { guard }).await?;
        Ok(Response::new(pb::GetSecondFactorsResponse {
            totp_enrolled_at: factors.totp_enrolled_at.map(timestamp),
            totp_last_used_at: factors.totp_last_used_at.map(timestamp),
            recovery_codes_left: count(factors.recovery_codes_left),
        }))
    }
}
