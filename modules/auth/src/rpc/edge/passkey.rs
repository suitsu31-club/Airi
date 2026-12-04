//! `app.auth.edge.PasskeySignInService`.

use super::sign_in::{client_ip, step};
use crate::services::passkey::{FinishPasskeySignIn, PasskeyService, StartPasskeySignIn};
use crate::services::sign_in::Reported;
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
        let request = request.into_inner();
        let reported = self
            .passkeys
            .process(FinishPasskeySignIn {
                flow: request.flow,
                credential: request.credential,
                ip,
            })
            .await?;
        Ok(Response::new(match reported {
            Reported::Accepted(next) => pb::FinishPasskeySignInResponse {
                accepted: true,
                step: Some(step(next)),
            },
            Reported::Rejected => pb::FinishPasskeySignInResponse {
                accepted: false,
                step: None,
            },
        }))
    }
}
