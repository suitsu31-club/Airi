//! `app.notification.api.InboxService`.

use super::convert;
use crate::services::inbox::{CountUnread, InboxService, ListInbox, MarkAllRead, MarkRead};
use app_protobuf::notification::api as pb;
use app_protobuf::notification::api::inbox_service_server::InboxService as InboxApi;
use base::rpc::convert::uuid;
use base::rpc::guard;
use kanau::processor::Processor;
use membership::services::access::{Guard, SubjectObject};
use membership::services::resolver::PermissionResolver;
use rebac::IsSelf;
use tonic::{Request, Response, Status};

/// The caller's inbox over gRPC.
#[derive(Clone)]
pub struct InboxRpc {
    inbox: InboxService,
    resolver: PermissionResolver,
}

impl InboxRpc {
    pub const fn new(inbox: InboxService, resolver: PermissionResolver) -> Self {
        Self { inbox, resolver }
    }

    /// The caller of `request`, proven to act on its own inbox.
    async fn own<T>(
        &self,
        request: &Request<T>,
    ) -> Result<Guard<SubjectObject, IsSelf<PermissionResolver>>, Status> {
        let caller = base::rpc::caller(request)?;
        let own = SubjectObject(caller.subject());
        Ok(guard::<_, IsSelf<PermissionResolver>>(&self.resolver, caller, own).await?)
    }
}

#[tonic::async_trait]
impl InboxApi for InboxRpc {
    #[tracing::instrument(skip_all, err)]
    async fn list_inbox_items(
        &self,
        request: Request<pb::ListInboxItemsRequest>,
    ) -> Result<Response<pb::ListInboxItemsResponse>, Status> {
        let guard = self.own(&request).await?;
        let page = convert::page(request.get_ref().page.as_ref())?;
        let page = self.inbox.process(ListInbox { guard, page }).await?;
        let next_page_token = convert::next_page_token(&page);
        Ok(Response::new(pb::ListInboxItemsResponse {
            items: page.items.into_iter().map(convert::inbox_item).collect(),
            next_page_token,
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn count_unread_inbox_items(
        &self,
        request: Request<pb::CountUnreadInboxItemsRequest>,
    ) -> Result<Response<pb::CountUnreadInboxItemsResponse>, Status> {
        let guard = self.own(&request).await?;
        let unread = self.inbox.process(CountUnread { guard }).await?;
        Ok(Response::new(pb::CountUnreadInboxItemsResponse {
            unread: convert::count(unread),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn mark_inbox_item_read(
        &self,
        request: Request<pb::MarkInboxItemReadRequest>,
    ) -> Result<Response<pb::MarkInboxItemReadResponse>, Status> {
        let guard = self.own(&request).await?;
        let item = uuid(&request.get_ref().item_id)?;
        self.inbox.process(MarkRead { guard, item }).await?;
        Ok(Response::new(pb::MarkInboxItemReadResponse {}))
    }

    #[tracing::instrument(skip_all, err)]
    async fn mark_all_inbox_items_read(
        &self,
        request: Request<pb::MarkAllInboxItemsReadRequest>,
    ) -> Result<Response<pb::MarkAllInboxItemsReadResponse>, Status> {
        let guard = self.own(&request).await?;
        let marked = self.inbox.process(MarkAllRead { guard }).await?;
        Ok(Response::new(pb::MarkAllInboxItemsReadResponse {
            marked: convert::count(marked),
        }))
    }
}
