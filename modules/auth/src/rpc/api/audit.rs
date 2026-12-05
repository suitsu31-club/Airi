//! `app.auth.api.AuditService`.

use super::convert;
use crate::permissions::ReadAuditLog;
use crate::services::audit::{AuditService, ListAuditLog, ListOwnActivity};
use app_protobuf::auth::api as pb;
use app_protobuf::auth::api::audit_service_server::AuditService as AuditApi;
use base::entities::db::audit_record::AuditFilter;
use base::rpc::convert::{primitive, uuid};
use base::rpc::guard;
use kanau::processor::Processor;
use membership::services::access::{Allowed, SubjectObject};
use membership::services::resolver::PermissionResolver;
use rebac::{IsSelf, Organization};
use tonic::{Request, Response, Status};

/// The audit log over gRPC.
#[derive(Clone)]
pub struct AuditRpc {
    audit: AuditService,
    resolver: PermissionResolver,
}

impl AuditRpc {
    pub const fn new(audit: AuditService, resolver: PermissionResolver) -> Self {
        Self { audit, resolver }
    }
}

#[tonic::async_trait]
impl AuditApi for AuditRpc {
    #[tracing::instrument(skip_all, err)]
    async fn list_audit_records(
        &self,
        request: Request<pb::ListAuditRecordsRequest>,
    ) -> Result<Response<pb::ListAuditRecordsResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let message = request.get_ref();
        let filter = AuditFilter {
            actor: message.actor_id.as_deref().map(uuid).transpose()?,
            subject: message.subject_id.as_deref().map(uuid).transpose()?,
            action: message.action.clone(),
            since: message.since.as_ref().map(primitive).transpose()?,
            until: message.until.as_ref().map(primitive).transpose()?,
        };
        let page = convert::page(message.page.as_ref())?;
        let guard =
            guard::<_, Allowed<ReadAuditLog, Organization>>(&self.resolver, caller, Organization)
                .await?;
        let page = self
            .audit
            .process(ListAuditLog {
                guard,
                filter,
                page,
            })
            .await?;
        let next_page_token = convert::next_page_token(&page);
        Ok(Response::new(pb::ListAuditRecordsResponse {
            records: page.items.into_iter().map(convert::audit_record).collect(),
            next_page_token,
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_own_activity(
        &self,
        request: Request<pb::ListOwnActivityRequest>,
    ) -> Result<Response<pb::ListOwnActivityResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let page = convert::page(request.get_ref().page.as_ref())?;
        let own = SubjectObject(caller.subject());
        let guard = guard::<_, IsSelf<PermissionResolver>>(&self.resolver, caller, own).await?;
        let page = self.audit.process(ListOwnActivity { guard, page }).await?;
        let next_page_token = convert::next_page_token(&page);
        Ok(Response::new(pb::ListOwnActivityResponse {
            records: page.items.into_iter().map(convert::audit_record).collect(),
            next_page_token,
        }))
    }
}
