//! `app.connection.edge.LogoutService`.

use crate::services::logout::{AnswerLogout, DescribeLogout, LogoutService};
use app_protobuf::connection::edge as pb;
use app_protobuf::connection::edge::logout_service_server::LogoutService as LogoutApi;
use kanau::processor::Processor;
use tonic::{Request, Response, Status};

/// The sign-out confirmation page over gRPC.
#[derive(Clone)]
pub struct LogoutEdgeRpc {
    logout: LogoutService,
}

impl LogoutEdgeRpc {
    pub const fn new(logout: LogoutService) -> Self {
        Self { logout }
    }
}

#[tonic::async_trait]
impl LogoutApi for LogoutEdgeRpc {
    #[tracing::instrument(skip_all, err)]
    async fn describe_logout(
        &self,
        request: Request<pb::DescribeLogoutRequest>,
    ) -> Result<Response<pb::LogoutDescription>, Status> {
        let description = self
            .logout
            .process(DescribeLogout {
                request: request.into_inner().request,
            })
            .await?;
        let application = description.application;
        Ok(Response::new(pb::LogoutDescription {
            application_id: application.as_ref().map(|app| app.id.0.to_string()),
            application_name: application.as_ref().map(|app| app.name.clone()),
            icon_url: application.and_then(|app| app.icon_url),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn answer_logout(
        &self,
        request: Request<pb::AnswerLogoutRequest>,
    ) -> Result<Response<pb::LogoutStep>, Status> {
        let caller = base::rpc::caller(&request).ok();
        let req = request.into_inner();
        let location = self
            .logout
            .process(AnswerLogout {
                request: req.request,
                caller,
                confirm: req.confirm,
            })
            .await?;
        Ok(Response::new(pb::LogoutStep { location }))
    }
}
