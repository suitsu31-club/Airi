//! `app.auth.edge.UpstreamSignInService`.

use super::sign_in::client_ip;
use crate::entities::db::upstream_provider::UpstreamProviderId;
use crate::rpc::api::convert::{own, upstream_kind_proto, verified};
use crate::services::SteppedUp;
use crate::services::upstream::{
    Authorization, BeginUpstreamLink, BeginUpstreamSignIn, Enrolment, ListSignInProviders,
    UpstreamService,
};
use app_protobuf::auth::edge as pb;
use app_protobuf::auth::edge::upstream_sign_in_service_server::UpstreamSignInService as UpstreamApi;
use base::Error;
use base::rpc::convert::uuid;
use base::rpc::edge::client;
use base::rpc::guard;
use kanau::processor::Processor;
use membership::services::member::MemberId;
use membership::services::resolver::PermissionResolver;
use membership::utils::text::{VALID_DISPLAY_NAME, VALID_USERNAME};
use tonic::{Request, Response, Status};

/// Upstream providers in the sign-in flow over gRPC, for the web server.
#[derive(Clone)]
pub struct UpstreamSignInRpc {
    upstream: UpstreamService,
    resolver: PermissionResolver,
}

impl UpstreamSignInRpc {
    pub const fn new(upstream: UpstreamService, resolver: PermissionResolver) -> Self {
        Self { upstream, resolver }
    }
}

fn provider_id(text: &str) -> Result<UpstreamProviderId, Error> {
    uuid(text).map(UpstreamProviderId)
}

fn enrolment(enrolment: pb::UpstreamEnrolment) -> Result<Enrolment, Error> {
    Ok(Enrolment {
        member: MemberId(uuid(&enrolment.member_id)?),
        username: enrolment
            .username
            .map(|name| verified(&VALID_USERNAME, name))
            .transpose()?,
        display_name: enrolment
            .display_name
            .map(|name| verified(&VALID_DISPLAY_NAME, name))
            .transpose()?,
    })
}

fn authorization(authorization: Authorization) -> pb::UpstreamAuthorization {
    pb::UpstreamAuthorization {
        url: authorization.url,
        binding: authorization.binding,
    }
}

#[tonic::async_trait]
impl UpstreamApi for UpstreamSignInRpc {
    #[tracing::instrument(skip_all, err)]
    async fn list_sign_in_providers(
        &self,
        request: Request<pb::ListSignInProvidersRequest>,
    ) -> Result<Response<pb::ListSignInProvidersResponse>, Status> {
        client(&request)?;
        let providers = self.upstream.process(ListSignInProviders).await?;
        Ok(Response::new(pb::ListSignInProvidersResponse {
            providers: providers
                .into_iter()
                .map(|provider| pb::SignInProvider {
                    id: provider.id.0.to_string(),
                    kind: upstream_kind_proto(provider.kind).into(),
                    display_name: provider.display_name,
                })
                .collect(),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn begin_upstream_sign_in(
        &self,
        request: Request<pb::BeginUpstreamSignInRequest>,
    ) -> Result<Response<pb::UpstreamAuthorization>, Status> {
        let ip = client_ip(&request)?;
        let request = request.into_inner();
        let provider = provider_id(&request.provider_id)?;
        let enrolment = request.enrolment.map(enrolment).transpose()?;
        let begun = self
            .upstream
            .process(BeginUpstreamSignIn {
                flow: request.flow,
                provider,
                return_to: request.return_to,
                enrolment,
                ip,
            })
            .await?;
        Ok(Response::new(authorization(begun)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn begin_upstream_link(
        &self,
        request: Request<pb::BeginUpstreamLinkRequest>,
    ) -> Result<Response<pb::UpstreamAuthorization>, Status> {
        client(&request)?;
        let caller = base::rpc::caller(&request)?;
        let member = own(&caller)?;
        let request = request.into_inner();
        let provider = provider_id(&request.provider_id)?;
        let guard = guard::<_, SteppedUp>(&self.resolver, caller, member).await?;
        let begun = self
            .upstream
            .process(BeginUpstreamLink {
                guard,
                provider,
                return_to: request.return_to,
            })
            .await?;
        Ok(Response::new(authorization(begun)))
    }
}
