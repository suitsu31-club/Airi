//! `app.auth.edge.SignInService`.

use crate::rpc::api::convert::auth_method_proto;
use crate::services::sign_in::{
    CompleteSignIn, FindStep, Reported, SignInService, StartSignIn, StartStepUp, Started, Step,
};
use app_protobuf::auth::edge as pb;
use app_protobuf::auth::edge::sign_in_service_server::SignInService as SignInApi;
use base::rpc::convert::timestamp;
use base::rpc::edge::client;
use kanau::processor::Processor;
use std::net::IpAddr;
use tonic::{Request, Response, Status};

/// The sign-in flow over gRPC, for the web server.
#[derive(Clone)]
pub struct SignInRpc {
    sign_in: SignInService,
}

impl SignInRpc {
    pub const fn new(sign_in: SignInService) -> Self {
        Self { sign_in }
    }
}

/// The address of the visitor the call is made for. A flow is limited by
/// it, so a call without one is `INVALID_ARGUMENT`.
pub(super) fn client_ip<T>(request: &Request<T>) -> Result<IpAddr, Status> {
    client(request)?
        .ip
        .ok_or_else(|| Status::invalid_argument("x-client-ip is required"))
}

/// The wire form of a step.
pub(super) fn step(step: Step) -> pb::SignInStep {
    let kind = match step {
        Step::Primary(_) => pb::SignInStepKind::Primary,
        Step::SecondFactor(_) => pb::SignInStepKind::SecondFactor,
        Step::Complete => pb::SignInStepKind::Complete,
    };
    pb::SignInStep {
        kind: kind.into(),
        methods: step
            .methods()
            .iter()
            .map(|method| auth_method_proto(method.auth_method()).into())
            .collect(),
    }
}

/// The wire form of a report: whether the credential counted, and the
/// step it led to.
pub(super) fn reported(reported: Reported) -> (bool, Option<pb::SignInStep>) {
    match reported {
        Reported::Accepted(next) => (true, Some(step(next))),
        Reported::Rejected => (false, None),
    }
}

#[tonic::async_trait]
impl SignInApi for SignInRpc {
    #[tracing::instrument(skip_all, err)]
    async fn start_sign_in(
        &self,
        request: Request<pb::StartSignInRequest>,
    ) -> Result<Response<pb::StartSignInResponse>, Status> {
        let ip = client_ip(&request)?;
        let request = request.into_inner();
        let Started { flow, step: next } = self
            .sign_in
            .process(StartSignIn {
                identifier: request.identifier,
                return_to: request.return_to,
                ip,
            })
            .await?;
        Ok(Response::new(pb::StartSignInResponse {
            flow,
            step: Some(step(next)),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn start_step_up(
        &self,
        request: Request<pb::StartStepUpRequest>,
    ) -> Result<Response<pb::StartStepUpResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let ip = client_ip(&request)?;
        let Started { flow, step: next } = self
            .sign_in
            .process(StartStepUp {
                caller,
                return_to: request.into_inner().return_to,
                ip,
            })
            .await?;
        Ok(Response::new(pb::StartStepUpResponse {
            flow,
            step: Some(step(next)),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn get_sign_in_step(
        &self,
        request: Request<pb::GetSignInStepRequest>,
    ) -> Result<Response<pb::GetSignInStepResponse>, Status> {
        client(&request)?;
        let next = self
            .sign_in
            .process(FindStep {
                flow: request.into_inner().flow,
            })
            .await?;
        Ok(Response::new(pb::GetSignInStepResponse {
            step: Some(step(next)),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn complete_sign_in(
        &self,
        request: Request<pb::CompleteSignInRequest>,
    ) -> Result<Response<pb::CompleteSignInResponse>, Status> {
        let ip = client_ip(&request)?;
        let user_agent = client(&request)?.user_agent.clone();
        let completed = self
            .sign_in
            .process(CompleteSignIn {
                flow: request.into_inner().flow,
                ip,
                user_agent,
            })
            .await?;
        let (session_token, session_expires_at) = match completed.session {
            Some(created) => (
                Some(created.token),
                Some(timestamp(created.session.expires_at)),
            ),
            None => (None, None),
        };
        Ok(Response::new(pb::CompleteSignInResponse {
            session_token,
            session_expires_at,
            return_to: completed.return_to,
        }))
    }
}
