//! `app.membership.api.SiteSettingsService`.

use super::convert;
use crate::permissions::{ReadSite, WriteSite};
use crate::services::access::Allowed;
use crate::services::resolver::PermissionResolver;
use crate::services::site::{GetSiteSettings, SiteSettingsService, UpdateSiteSettings};
use crate::utils::text::{VALID_DISPLAY_NAME, VALID_GROUP_DESCRIPTION, VALID_LOCALE};
use app_protobuf::membership::api as pb;
use app_protobuf::membership::api::site_settings_service_server::SiteSettingsService as SiteSettingsApi;
use base::Error;
use base::config::WebOrigin;
use base::rpc::guard;
use kanau::processor::Processor;
use rebac::Organization;
use tonic::{Request, Response, Status};

/// The site's settings over gRPC.
#[derive(Clone)]
pub struct SiteSettingsRpc {
    settings: SiteSettingsService,
    resolver: PermissionResolver,
}

impl SiteSettingsRpc {
    pub const fn new(settings: SiteSettingsService, resolver: PermissionResolver) -> Self {
        Self { settings, resolver }
    }
}

#[tonic::async_trait]
impl SiteSettingsApi for SiteSettingsRpc {
    #[tracing::instrument(skip_all, err)]
    async fn get_site_settings(
        &self,
        request: Request<pb::GetSiteSettingsRequest>,
    ) -> Result<Response<pb::SiteSettings>, Status> {
        let caller = base::rpc::caller(&request)?;
        let guard =
            guard::<_, Allowed<ReadSite, Organization>>(&self.resolver, caller, Organization)
                .await?;
        let site = self.settings.process(GetSiteSettings { guard }).await?;
        Ok(Response::new(convert::site_settings(site)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn update_site_settings(
        &self,
        request: Request<pb::UpdateSiteSettingsRequest>,
    ) -> Result<Response<pb::SiteSettings>, Status> {
        let caller = base::rpc::caller(&request)?;
        let settings = request.into_inner().settings.ok_or(Error::InvalidInput)?;
        let site_name = convert::verified(&VALID_DISPLAY_NAME, settings.site_name)?;
        let site_description =
            convert::verified(&VALID_GROUP_DESCRIPTION, settings.site_description)?;
        let register_mode = convert::register_mode(settings.register_mode)?;
        let default_locale = convert::verified(&VALID_LOCALE, settings.default_locale)?;
        let web_origin =
            WebOrigin::try_from(settings.web_origin).map_err(|_| Error::InvalidInput)?;
        let guard =
            guard::<_, Allowed<WriteSite, Organization>>(&self.resolver, caller, Organization)
                .await?;
        let site = self
            .settings
            .process(UpdateSiteSettings {
                guard,
                site_name,
                site_description,
                register_mode,
                default_locale,
                web_origin,
            })
            .await?;
        Ok(Response::new(convert::site_settings(site)))
    }
}
