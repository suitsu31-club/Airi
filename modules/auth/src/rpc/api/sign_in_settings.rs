//! `app.auth.api.SignInSettingsService`.

use super::convert;
use crate::permissions::{ReadSignInSettings, WriteSignInSettings};
use crate::services::settings::{
    GetSignInSettings, ReadSettingsGuard, SignInSettingsService, UpdateSessionLifetimes,
    UpdateSignInPolicy, WriteSettingsGuard,
};
use app_protobuf::auth::api as pb;
use app_protobuf::auth::api::sign_in_settings_service_server::SignInSettingsService as SettingsApi;
use base::Error;
use base::rpc::guard;
use kanau::processor::Processor;
use membership::services::access::Allowed;
use membership::services::resolver::PermissionResolver;
use rebac::{Caller, Organization};
use tonic::{Request, Response, Status};

/// The sign-in settings over gRPC, for administrators.
#[derive(Clone)]
pub struct SignInSettingsRpc {
    settings: SignInSettingsService,
    resolver: PermissionResolver,
}

impl SignInSettingsRpc {
    pub const fn new(settings: SignInSettingsService, resolver: PermissionResolver) -> Self {
        Self { settings, resolver }
    }

    async fn read(&self, caller: Caller) -> Result<ReadSettingsGuard, Error> {
        guard::<_, Allowed<ReadSignInSettings, Organization>>(&self.resolver, caller, Organization)
            .await
    }

    async fn write(&self, caller: Caller) -> Result<WriteSettingsGuard, Error> {
        guard::<_, Allowed<WriteSignInSettings, Organization>>(&self.resolver, caller, Organization)
            .await
    }
}

#[tonic::async_trait]
impl SettingsApi for SignInSettingsRpc {
    #[tracing::instrument(skip_all, err)]
    async fn get_sign_in_settings(
        &self,
        request: Request<pb::GetSignInSettingsRequest>,
    ) -> Result<Response<pb::SignInSettings>, Status> {
        let caller = base::rpc::caller(&request)?;
        let guard = self.read(caller).await?;
        let settings = self.settings.process(GetSignInSettings { guard }).await?;
        Ok(Response::new(convert::sign_in_settings(settings)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn update_sign_in_policy(
        &self,
        request: Request<pb::UpdateSignInPolicyRequest>,
    ) -> Result<Response<pb::SignInSettings>, Status> {
        let caller = base::rpc::caller(&request)?;
        let policy = convert::sign_in_policy(request.into_inner().policy)?;
        let guard = self.write(caller).await?;
        let settings = self
            .settings
            .process(UpdateSignInPolicy { guard, policy })
            .await?;
        Ok(Response::new(convert::sign_in_settings(settings)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn update_session_lifetimes(
        &self,
        request: Request<pb::UpdateSessionLifetimesRequest>,
    ) -> Result<Response<pb::SignInSettings>, Status> {
        let caller = base::rpc::caller(&request)?;
        let session = convert::session_lifetimes(request.into_inner().session)?;
        let guard = self.write(caller).await?;
        let settings = self
            .settings
            .process(UpdateSessionLifetimes { guard, session })
            .await?;
        Ok(Response::new(convert::sign_in_settings(settings)))
    }
}
