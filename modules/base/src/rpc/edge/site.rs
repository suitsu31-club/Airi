//! `app.base.edge.SiteService`.

use crate::config::SiteMetadataConfig;
use crate::services::config::{ConfigLoader, LoadConfig};
use app_protobuf::base::edge as pb;
use app_protobuf::base::edge::site_service_server::SiteService;
use kanau::processor::Processor;
use tonic::{Request, Response, Status};

/// The site's metadata over gRPC, for the web server.
#[derive(Clone)]
pub struct SiteRpc {
    config: ConfigLoader,
}

impl SiteRpc {
    pub const fn new(config: ConfigLoader) -> Self {
        Self { config }
    }
}

#[tonic::async_trait]
impl SiteService for SiteRpc {
    #[tracing::instrument(skip_all, err)]
    async fn get_site_metadata(
        &self,
        _: Request<pb::GetSiteMetadataRequest>,
    ) -> Result<Response<pb::GetSiteMetadataResponse>, Status> {
        let site = self
            .config
            .process(LoadConfig::<SiteMetadataConfig>::new())
            .await?;
        Ok(Response::new(pb::GetSiteMetadataResponse {
            site_name: site.site_name,
            site_description: site.site_description,
            web_origin: site.web_origin.into(),
        }))
    }
}
