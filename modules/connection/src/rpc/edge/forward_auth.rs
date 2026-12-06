//! `app.connection.edge.ForwardAuthService`.

use crate::services::forward_auth::{BeginForwardAuth, ForwardAuthService, Step, StepKind};
use app_protobuf::connection::edge as pb;
use app_protobuf::connection::edge::forward_auth_service_server::ForwardAuthService as ForwardAuthApi;
use kanau::processor::Processor;
use tonic::{Request, Response, Status};

/// The forward-auth page over gRPC.
#[derive(Clone)]
pub struct ForwardAuthEdgeRpc {
    forward_auth: ForwardAuthService,
}

impl ForwardAuthEdgeRpc {
    pub const fn new(forward_auth: ForwardAuthService) -> Self {
        Self { forward_auth }
    }
}

fn step(step: Step) -> pb::ForwardAuthStep {
    let kind = match step.kind {
        StepKind::Callback => pb::ForwardAuthStepKind::Callback,
        StepKind::SignIn => pb::ForwardAuthStepKind::SignIn,
        StepKind::AccessDenied => pb::ForwardAuthStepKind::AccessDenied,
    };
    pb::ForwardAuthStep {
        kind: kind.into(),
        location: step.location,
    }
}

#[tonic::async_trait]
impl ForwardAuthApi for ForwardAuthEdgeRpc {
    #[tracing::instrument(skip_all, err)]
    async fn begin_forward_auth(
        &self,
        request: Request<pb::BeginForwardAuthRequest>,
    ) -> Result<Response<pb::ForwardAuthStep>, Status> {
        let caller = base::rpc::caller(&request).ok();
        let req = request.into_inner();
        let next = self
            .forward_auth
            .process(BeginForwardAuth {
                rd: req.rd,
                state: req.state,
                caller,
            })
            .await?;
        Ok(Response::new(step(next)))
    }
}
