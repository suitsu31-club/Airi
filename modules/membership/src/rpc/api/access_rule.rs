//! `app.membership.api.AccessRuleService`.

use super::convert;
use crate::permissions::{ReadAccessRules, WriteAccessRules};
use crate::services::access::{OwnerOr, ResourceObject};
use crate::services::access_rule::{AccessRuleService, GetAccessRule, SetAccessRule};
use crate::services::resolver::PermissionResolver;
use app_protobuf::membership::api as pb;
use app_protobuf::membership::api::access_rule_service_server::AccessRuleService as AccessRuleApi;
use base::rpc::guard;
use kanau::processor::Processor;
use tonic::{Request, Response, Status};

/// Access rules over gRPC.
#[derive(Clone)]
pub struct AccessRuleRpc {
    rules: AccessRuleService,
    resolver: PermissionResolver,
}

impl AccessRuleRpc {
    pub const fn new(rules: AccessRuleService, resolver: PermissionResolver) -> Self {
        Self { rules, resolver }
    }
}

#[tonic::async_trait]
impl AccessRuleApi for AccessRuleRpc {
    #[tracing::instrument(skip_all, err)]
    async fn get_access_rule(
        &self,
        request: Request<pb::GetAccessRuleRequest>,
    ) -> Result<Response<pb::AccessRule>, Status> {
        let caller = base::rpc::caller(&request)?;
        let resource = convert::resource(request.get_ref().resource.as_ref())?;
        let guard = guard::<_, OwnerOr<ReadAccessRules, ResourceObject>>(
            &self.resolver,
            caller,
            ResourceObject(resource),
        )
        .await?;
        let rule = self.rules.process(GetAccessRule { guard }).await?;
        Ok(Response::new(convert::access_rule(rule)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn set_access_rule(
        &self,
        request: Request<pb::SetAccessRuleRequest>,
    ) -> Result<Response<pb::AccessRule>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let resource = convert::resource(req.resource.as_ref())?;
        let groups = req
            .group_ids
            .iter()
            .map(|id| convert::group_id(id))
            .collect::<Result<_, _>>()?;
        let roles = req
            .role_ids
            .iter()
            .map(|id| convert::role_id(id))
            .collect::<Result<_, _>>()?;
        let guard = guard::<_, OwnerOr<WriteAccessRules, ResourceObject>>(
            &self.resolver,
            caller,
            ResourceObject(resource),
        )
        .await?;
        let rule = self
            .rules
            .process(SetAccessRule {
                guard,
                everyone: req.everyone,
                groups,
                roles,
            })
            .await?;
        Ok(Response::new(convert::access_rule(rule)))
    }
}
