//! `app.auth.edge.PasswordSignInService`.

use super::sign_in::{client_ip, reported};
use crate::services::password::{CheckPassword, EnrolPassword, PasswordService};
use app_protobuf::auth::edge as pb;
use app_protobuf::auth::edge::password_sign_in_service_server::PasswordSignInService as PasswordSignInApi;
use base::rpc::edge::client;
use kanau::processor::Processor;
use tonic::{Request, Response, Status};

/// Passwords in the sign-in flow over gRPC, for the web server.
#[derive(Clone)]
pub struct PasswordSignInRpc {
    passwords: PasswordService,
}

impl PasswordSignInRpc {
    pub const fn new(passwords: PasswordService) -> Self {
        Self { passwords }
    }
}

#[tonic::async_trait]
impl PasswordSignInApi for PasswordSignInRpc {
    #[tracing::instrument(skip_all, err)]
    async fn check_password(
        &self,
        request: Request<pb::CheckPasswordRequest>,
    ) -> Result<Response<pb::CheckPasswordResponse>, Status> {
        let ip = client_ip(&request)?;
        let user_agent = client(&request)?.user_agent.clone();
        let request = request.into_inner();
        let (accepted, step) = reported(
            self.passwords
                .process(CheckPassword {
                    flow: request.flow,
                    password: request.password,
                    ip,
                    user_agent,
                })
                .await?,
        );
        Ok(Response::new(pb::CheckPasswordResponse { accepted, step }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn enrol_password(
        &self,
        request: Request<pb::EnrolPasswordRequest>,
    ) -> Result<Response<pb::EnrolPasswordResponse>, Status> {
        let ip = client_ip(&request)?;
        let user_agent = client(&request)?.user_agent.clone();
        let request = request.into_inner();
        let (accepted, step) = reported(
            self.passwords
                .process(EnrolPassword {
                    flow: request.flow,
                    password: request.password,
                    ip,
                    user_agent,
                })
                .await?,
        );
        Ok(Response::new(pb::EnrolPasswordResponse { accepted, step }))
    }
}
