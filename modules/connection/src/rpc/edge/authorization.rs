//! `app.connection.edge.AuthorizationService`.

use crate::services::authorization::{
    AnswerConsent, AuthorizationService, CancelAuthorization, ContinueAuthorization,
    DescribeAuthorization, Next, NextKind,
};
use app_protobuf::connection::edge as pb;
use app_protobuf::connection::edge::authorization_service_server::AuthorizationService as AuthorizationApi;
use kanau::processor::Processor;
use tonic::{Request, Response, Status};

/// The pages of an authorization request over gRPC.
#[derive(Clone)]
pub struct AuthorizationEdgeRpc {
    authorization: AuthorizationService,
}

impl AuthorizationEdgeRpc {
    pub const fn new(authorization: AuthorizationService) -> Self {
        Self { authorization }
    }
}

fn next_step(next: Next) -> pb::NextStep {
    let kind = match next.kind {
        NextKind::Client => pb::NextStepKind::Client,
        NextKind::SignIn => pb::NextStepKind::SignIn,
        NextKind::Consent => pb::NextStepKind::Consent,
        NextKind::AccessDenied => pb::NextStepKind::AccessDenied,
        NextKind::Error => pb::NextStepKind::Error,
    };
    pb::NextStep {
        kind: kind.into(),
        location: next.location,
    }
}

#[tonic::async_trait]
impl AuthorizationApi for AuthorizationEdgeRpc {
    #[tracing::instrument(skip_all, err)]
    async fn describe_authorization(
        &self,
        request: Request<pb::DescribeAuthorizationRequest>,
    ) -> Result<Response<pb::AuthorizationDescription>, Status> {
        let description = self
            .authorization
            .process(DescribeAuthorization {
                request: request.into_inner().request,
            })
            .await?;
        Ok(Response::new(pb::AuthorizationDescription {
            application_id: description.application_id.0.to_string(),
            application_name: description.application_name,
            icon_url: description.icon_url,
            scopes: description.scopes,
            login_hint: description.login_hint,
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn continue_authorization(
        &self,
        request: Request<pb::ContinueAuthorizationRequest>,
    ) -> Result<Response<pb::NextStep>, Status> {
        let caller = base::rpc::caller(&request).ok();
        let next = self
            .authorization
            .process(ContinueAuthorization {
                request: request.into_inner().request,
                caller,
            })
            .await?;
        Ok(Response::new(next_step(next)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn answer_consent(
        &self,
        request: Request<pb::AnswerConsentRequest>,
    ) -> Result<Response<pb::NextStep>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let next = self
            .authorization
            .process(AnswerConsent {
                request: req.request,
                caller,
                approve: req.approve,
            })
            .await?;
        Ok(Response::new(next_step(next)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn cancel_authorization(
        &self,
        request: Request<pb::CancelAuthorizationRequest>,
    ) -> Result<Response<pb::NextStep>, Status> {
        let next = self
            .authorization
            .process(CancelAuthorization {
                request: request.into_inner().request,
            })
            .await?;
        Ok(Response::new(next_step(next)))
    }
}
