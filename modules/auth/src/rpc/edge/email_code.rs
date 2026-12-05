//! `app.auth.edge.EmailCodeSignInService`.

use super::sign_in::{client_ip, reported, step};
use crate::services::email_code::{
    CheckEmailCode, ConfirmSignInLink, EmailCodeService, LinkConfirmed, LinkOpened, OpenSignInLink,
    RequestSignInCode,
};
use crate::services::sign_in::Reported;
use app_protobuf::auth::edge as pb;
use app_protobuf::auth::edge::email_code_sign_in_service_server::EmailCodeSignInService as EmailCodeSignInApi;
use base::rpc::convert::timestamp;
use base::rpc::edge::client;
use kanau::processor::Processor;
use tonic::{Request, Response, Status};

/// Mailed codes and links in the sign-in flow over gRPC, for the web
/// server.
#[derive(Clone)]
pub struct EmailCodeSignInRpc {
    codes: EmailCodeService,
}

impl EmailCodeSignInRpc {
    pub const fn new(codes: EmailCodeService) -> Self {
        Self { codes }
    }
}

#[tonic::async_trait]
impl EmailCodeSignInApi for EmailCodeSignInRpc {
    #[tracing::instrument(skip_all, err)]
    async fn request_email_code(
        &self,
        request: Request<pb::RequestEmailCodeRequest>,
    ) -> Result<Response<pb::RequestEmailCodeResponse>, Status> {
        let ip = client_ip(&request)?;
        let expires_at = self
            .codes
            .process(RequestSignInCode {
                flow: request.into_inner().flow,
                ip,
            })
            .await?;
        Ok(Response::new(pb::RequestEmailCodeResponse {
            expires_at: Some(timestamp(expires_at)),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn check_email_code(
        &self,
        request: Request<pb::CheckEmailCodeRequest>,
    ) -> Result<Response<pb::CheckEmailCodeResponse>, Status> {
        let ip = client_ip(&request)?;
        let user_agent = client(&request)?.user_agent.clone();
        let request = request.into_inner();
        let (accepted, step) = reported(
            self.codes
                .process(CheckEmailCode {
                    flow: request.flow,
                    code: request.code,
                    ip,
                    user_agent,
                })
                .await?,
        );
        Ok(Response::new(pb::CheckEmailCodeResponse { accepted, step }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn open_magic_link(
        &self,
        request: Request<pb::OpenMagicLinkRequest>,
    ) -> Result<Response<pb::OpenMagicLinkResponse>, Status> {
        let ip = client_ip(&request)?;
        let user_agent = client(&request)?.user_agent.clone();
        let request = request.into_inner();
        let opened = self
            .codes
            .process(OpenSignInLink {
                link: request.link,
                flow: request.flow,
                ip,
                user_agent,
            })
            .await?;
        let (result, next, username) = match opened {
            LinkOpened::Reported(Reported::Accepted(next)) => {
                (pb::MagicLinkResult::Accepted, Some(step(next)), None)
            }
            LinkOpened::Reported(Reported::Rejected) => (pb::MagicLinkResult::Rejected, None, None),
            LinkOpened::ConfirmationRequired { username } => {
                (pb::MagicLinkResult::ConfirmationRequired, None, username)
            }
            LinkOpened::WrongBrowser => (pb::MagicLinkResult::WrongBrowser, None, None),
        };
        Ok(Response::new(pb::OpenMagicLinkResponse {
            result: result.into(),
            step: next,
            username,
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn confirm_magic_link(
        &self,
        request: Request<pb::ConfirmMagicLinkRequest>,
    ) -> Result<Response<pb::ConfirmMagicLinkResponse>, Status> {
        let ip = client_ip(&request)?;
        let user_agent = client(&request)?.user_agent.clone();
        let LinkConfirmed { flow, reported: r } = self
            .codes
            .process(ConfirmSignInLink {
                link: request.into_inner().link,
                ip,
                user_agent,
            })
            .await?;
        let (accepted, step) = reported(r);
        Ok(Response::new(pb::ConfirmMagicLinkResponse {
            flow,
            accepted,
            step,
        }))
    }
}
