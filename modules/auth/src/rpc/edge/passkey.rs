//! `app.auth.edge.PasskeySignInService`.

use super::sign_in::{client_ip, reported};
use crate::rpc::api::convert::verified;
use crate::services::passkey::{
    FinishPasskeyEnrolment, FinishPasskeySignIn, PasskeyService, StartPasskeyEnrolment,
    StartPasskeySignIn,
};
use crate::utils::name::VALID_CREDENTIAL_NAME;
use app_protobuf::auth::edge as pb;
use app_protobuf::auth::edge::passkey_sign_in_service_server::PasskeySignInService as PasskeySignInApi;
use base::rpc::edge::client;
use kanau::processor::Processor;
use tonic::{Request, Response, Status};

/// Passkeys in the sign-in flow over gRPC, for the web server.
#[derive(Clone)]
pub struct PasskeySignInRpc {
    passkeys: PasskeyService,
}

impl PasskeySignInRpc {
    pub const fn new(passkeys: PasskeyService) -> Self {
        Self { passkeys }
    }
}

#[tonic::async_trait]
impl PasskeySignInApi for PasskeySignInRpc {
    #[tracing::instrument(skip_all, err)]
    async fn start_passkey_sign_in(
        &self,
        request: Request<pb::StartPasskeySignInRequest>,
    ) -> Result<Response<pb::StartPasskeySignInResponse>, Status> {
        client(&request)?;
        let options = self
            .passkeys
            .process(StartPasskeySignIn {
                flow: request.into_inner().flow,
            })
            .await?;
        Ok(Response::new(pb::StartPasskeySignInResponse { options }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn finish_passkey_sign_in(
        &self,
        request: Request<pb::FinishPasskeySignInRequest>,
    ) -> Result<Response<pb::FinishPasskeySignInResponse>, Status> {
        let ip = client_ip(&request)?;
        let user_agent = client(&request)?.user_agent.clone();
        let request = request.into_inner();
        let (accepted, step) = reported(
            self.passkeys
                .process(FinishPasskeySignIn {
                    flow: request.flow,
                    credential: request.credential,
                    ip,
                    user_agent,
                })
                .await?,
        );
        Ok(Response::new(pb::FinishPasskeySignInResponse {
            accepted,
            step,
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn start_passkey_enrolment(
        &self,
        request: Request<pb::StartPasskeyEnrolmentRequest>,
    ) -> Result<Response<pb::StartPasskeyEnrolmentResponse>, Status> {
        client(&request)?;
        let options = self
            .passkeys
            .process(StartPasskeyEnrolment {
                flow: request.into_inner().flow,
            })
            .await?;
        Ok(Response::new(pb::StartPasskeyEnrolmentResponse { options }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn finish_passkey_enrolment(
        &self,
        request: Request<pb::FinishPasskeyEnrolmentRequest>,
    ) -> Result<Response<pb::FinishPasskeyEnrolmentResponse>, Status> {
        let ip = client_ip(&request)?;
        let user_agent = client(&request)?.user_agent.clone();
        let request = request.into_inner();
        let name = verified(&VALID_CREDENTIAL_NAME, request.name)?;
        let (accepted, step) = reported(
            self.passkeys
                .process(FinishPasskeyEnrolment {
                    flow: request.flow,
                    name,
                    credential: request.credential,
                    ip,
                    user_agent,
                })
                .await?,
        );
        Ok(Response::new(pb::FinishPasskeyEnrolmentResponse {
            accepted,
            step,
        }))
    }
}
