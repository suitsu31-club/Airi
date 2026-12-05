//! `app.auth.edge.TotpSignInService`.

use super::sign_in::{client_ip, reported};
use crate::services::totp::{CheckRecoveryCode, CheckTotp, TotpService};
use app_protobuf::auth::edge as pb;
use app_protobuf::auth::edge::totp_sign_in_service_server::TotpSignInService as TotpSignInApi;
use base::rpc::edge::client;
use kanau::processor::Processor;
use tonic::{Request, Response, Status};

/// TOTP and recovery codes in the sign-in flow over gRPC, for the web
/// server.
#[derive(Clone)]
pub struct TotpSignInRpc {
    totp: TotpService,
}

impl TotpSignInRpc {
    pub const fn new(totp: TotpService) -> Self {
        Self { totp }
    }
}

#[tonic::async_trait]
impl TotpSignInApi for TotpSignInRpc {
    #[tracing::instrument(skip_all, err)]
    async fn check_totp(
        &self,
        request: Request<pb::CheckTotpRequest>,
    ) -> Result<Response<pb::CheckTotpResponse>, Status> {
        let ip = client_ip(&request)?;
        let user_agent = client(&request)?.user_agent.clone();
        let request = request.into_inner();
        let (accepted, step) = reported(
            self.totp
                .process(CheckTotp {
                    flow: request.flow,
                    code: request.code,
                    ip,
                    user_agent,
                })
                .await?,
        );
        Ok(Response::new(pb::CheckTotpResponse { accepted, step }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn check_recovery_code(
        &self,
        request: Request<pb::CheckRecoveryCodeRequest>,
    ) -> Result<Response<pb::CheckRecoveryCodeResponse>, Status> {
        let ip = client_ip(&request)?;
        let user_agent = client(&request)?.user_agent.clone();
        let request = request.into_inner();
        let (accepted, step) = reported(
            self.totp
                .process(CheckRecoveryCode {
                    flow: request.flow,
                    code: request.code,
                    ip,
                    user_agent,
                })
                .await?,
        );
        Ok(Response::new(pb::CheckRecoveryCodeResponse {
            accepted,
            step,
        }))
    }
}
