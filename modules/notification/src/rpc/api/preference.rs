//! `app.notification.api.PreferenceService`.

use super::convert;
use crate::services::preference::{GetPreferences, PreferenceService, SetPreference};
use app_protobuf::notification::api as pb;
use app_protobuf::notification::api::preference_service_server::PreferenceService as PreferenceApi;
use base::rpc::guard;
use kanau::processor::Processor;
use membership::services::access::SubjectObject;
use membership::services::resolver::PermissionResolver;
use rebac::IsSelf;
use tonic::{Request, Response, Status};

/// The caller's notification preferences over gRPC.
#[derive(Clone)]
pub struct PreferenceRpc {
    preferences: PreferenceService,
    resolver: PermissionResolver,
}

impl PreferenceRpc {
    pub const fn new(preferences: PreferenceService, resolver: PermissionResolver) -> Self {
        Self {
            preferences,
            resolver,
        }
    }
}

#[tonic::async_trait]
impl PreferenceApi for PreferenceRpc {
    #[tracing::instrument(skip_all, err)]
    async fn get_preferences(
        &self,
        request: Request<pb::GetPreferencesRequest>,
    ) -> Result<Response<pb::GetPreferencesResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let own = SubjectObject(caller.subject());
        let guard = guard::<_, IsSelf<PermissionResolver>>(&self.resolver, caller, own).await?;
        let categories = self.preferences.process(GetPreferences { guard }).await?;
        Ok(Response::new(pb::GetPreferencesResponse {
            categories: categories
                .into_iter()
                .map(convert::category_choices)
                .collect(),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn set_preference(
        &self,
        request: Request<pb::SetPreferenceRequest>,
    ) -> Result<Response<pb::SetPreferenceResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let request = request.into_inner();
        let category = convert::category(request.category)?;
        let own = SubjectObject(caller.subject());
        let guard = guard::<_, IsSelf<PermissionResolver>>(&self.resolver, caller, own).await?;
        self.preferences
            .process(SetPreference {
                guard,
                category,
                channel: request.channel,
                enabled: request.enabled,
            })
            .await?;
        Ok(Response::new(pb::SetPreferenceResponse {}))
    }
}
