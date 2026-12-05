//! `app.auth.edge.SignInService`.

use crate::rpc::api::convert::{auth_method_proto, verified};
use crate::services::sign_in::{
    CompleteSignIn, EnrolmentView, FindEnrolment, FindStep, NameEnrolment, Reported, SignInService,
    StartEnrolment, StartEnrolmentFromLink, StartSignIn, StartStepUp, Started, StartedEnrolment,
    Step,
};
use app_protobuf::auth::edge as pb;
use app_protobuf::auth::edge::sign_in_service_server::SignInService as SignInApi;
use base::rpc::convert::{timestamp, uuid};
use base::rpc::edge::client;
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::utils::text::{VALID_DISPLAY_NAME, VALID_USERNAME};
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

/// The wire form of an enrolment.
fn enrolment(view: EnrolmentView) -> pb::Enrolment {
    pb::Enrolment {
        username: view.username,
        username_fixed: view.username_fixed,
        display_name: view.display_name,
        step: Some(step(view.step)),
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

    #[tracing::instrument(skip_all, err)]
    async fn start_enrolment(
        &self,
        request: Request<pb::StartEnrolmentRequest>,
    ) -> Result<Response<pb::StartEnrolmentResponse>, Status> {
        let ip = client_ip(&request)?;
        let request = request.into_inner();
        let member = MemberId(uuid(&request.member_id)?);
        let StartedEnrolment {
            flow,
            enrolment: view,
        } = self
            .sign_in
            .process(StartEnrolment {
                member,
                return_to: request.return_to,
                ip,
            })
            .await?;
        Ok(Response::new(pb::StartEnrolmentResponse {
            flow,
            enrolment: Some(enrolment(view)),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn start_enrolment_from_link(
        &self,
        request: Request<pb::StartEnrolmentFromLinkRequest>,
    ) -> Result<Response<pb::StartEnrolmentResponse>, Status> {
        let ip = client_ip(&request)?;
        let request = request.into_inner();
        let StartedEnrolment {
            flow,
            enrolment: view,
        } = self
            .sign_in
            .process(StartEnrolmentFromLink {
                link: request.link,
                return_to: request.return_to,
                ip,
            })
            .await?;
        Ok(Response::new(pb::StartEnrolmentResponse {
            flow,
            enrolment: Some(enrolment(view)),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn get_enrolment(
        &self,
        request: Request<pb::GetEnrolmentRequest>,
    ) -> Result<Response<pb::Enrolment>, Status> {
        client(&request)?;
        let view = self
            .sign_in
            .process(FindEnrolment {
                flow: request.into_inner().flow,
            })
            .await?;
        Ok(Response::new(enrolment(view)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn name_enrolment(
        &self,
        request: Request<pb::NameEnrolmentRequest>,
    ) -> Result<Response<pb::Enrolment>, Status> {
        client(&request)?;
        let request = request.into_inner();
        let view = self
            .sign_in
            .process(NameEnrolment {
                flow: request.flow,
                username: request
                    .username
                    .map(|name| verified(&VALID_USERNAME, name))
                    .transpose()?,
                display_name: request
                    .display_name
                    .map(|name| verified(&VALID_DISPLAY_NAME, name))
                    .transpose()?,
            })
            .await?;
        Ok(Response::new(enrolment(view)))
    }
}
