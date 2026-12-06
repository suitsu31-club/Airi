//! `app.connection.api.WebhookService`.

use super::convert;
use crate::permissions::{ReadWebhooks, WriteWebhooks};
use crate::services::webhook::{
    CreateWebhookEndpoint, DeleteWebhookEndpoint, GetWebhookEndpoint, ListWebhookDeliveries,
    ListWebhookEndpoints, ListWebhookEventTypes, ReadWebhooksGuard, RotateWebhookSecret,
    SendTestWebhook, UpdateWebhookEndpoint, WebhookService, WriteWebhooksGuard,
};
use app_protobuf::connection::api as pb;
use app_protobuf::connection::api::webhook_service_server::WebhookService as WebhookApi;
use base::Error;
use base::rpc::guard;
use kanau::processor::Processor;
use membership::services::access::Allowed;
use membership::services::resolver::PermissionResolver;
use rebac::{Caller, Organization};
use tonic::{Request, Response, Status};

/// Webhook endpoints and their delivery logs over gRPC.
#[derive(Clone)]
pub struct WebhookRpc {
    webhooks: WebhookService,
    resolver: PermissionResolver,
}

impl WebhookRpc {
    pub const fn new(webhooks: WebhookService, resolver: PermissionResolver) -> Self {
        Self { webhooks, resolver }
    }

    async fn read(&self, caller: Caller) -> Result<ReadWebhooksGuard, Error> {
        guard::<_, Allowed<ReadWebhooks, Organization>>(&self.resolver, caller, Organization).await
    }

    async fn write(&self, caller: Caller) -> Result<WriteWebhooksGuard, Error> {
        guard::<_, Allowed<WriteWebhooks, Organization>>(&self.resolver, caller, Organization).await
    }
}

#[tonic::async_trait]
impl WebhookApi for WebhookRpc {
    #[tracing::instrument(skip_all, err)]
    async fn list_webhook_event_types(
        &self,
        request: Request<pb::ListWebhookEventTypesRequest>,
    ) -> Result<Response<pb::ListWebhookEventTypesResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let guard = self.read(caller).await?;
        let types = self
            .webhooks
            .process(ListWebhookEventTypes { guard })
            .await?;
        Ok(Response::new(pb::ListWebhookEventTypesResponse {
            event_types: types.iter().map(|name| (*name).to_owned()).collect(),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_webhook_endpoints(
        &self,
        request: Request<pb::ListWebhookEndpointsRequest>,
    ) -> Result<Response<pb::ListWebhookEndpointsResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let guard = self.read(caller).await?;
        let endpoints = self
            .webhooks
            .process(ListWebhookEndpoints { guard })
            .await?;
        Ok(Response::new(pb::ListWebhookEndpointsResponse {
            endpoints: endpoints
                .into_iter()
                .map(convert::webhook_endpoint)
                .collect(),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn get_webhook_endpoint(
        &self,
        request: Request<pb::GetWebhookEndpointRequest>,
    ) -> Result<Response<pb::WebhookEndpoint>, Status> {
        let caller = base::rpc::caller(&request)?;
        let id = convert::webhook_endpoint_id(&request.get_ref().id)?;
        let guard = self.read(caller).await?;
        let endpoint = self
            .webhooks
            .process(GetWebhookEndpoint { guard, id })
            .await?;
        Ok(Response::new(convert::webhook_endpoint(endpoint)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn create_webhook_endpoint(
        &self,
        request: Request<pb::CreateWebhookEndpointRequest>,
    ) -> Result<Response<pb::CreateWebhookEndpointResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let guard = self.write(caller).await?;
        let created = self
            .webhooks
            .process(CreateWebhookEndpoint {
                guard,
                url: req.url,
                event_types: req.event_types,
            })
            .await?;
        Ok(Response::new(pb::CreateWebhookEndpointResponse {
            endpoint: Some(convert::webhook_endpoint(created.endpoint)),
            secret: created.secret.as_str().to_owned(),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn update_webhook_endpoint(
        &self,
        request: Request<pb::UpdateWebhookEndpointRequest>,
    ) -> Result<Response<pb::WebhookEndpoint>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let id = convert::webhook_endpoint_id(&req.id)?;
        let guard = self.write(caller).await?;
        let endpoint = self
            .webhooks
            .process(UpdateWebhookEndpoint {
                guard,
                id,
                url: req.url,
                event_types: req.event_types,
                enabled: req.enabled,
            })
            .await?;
        Ok(Response::new(convert::webhook_endpoint(endpoint)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn delete_webhook_endpoint(
        &self,
        request: Request<pb::DeleteWebhookEndpointRequest>,
    ) -> Result<Response<pb::DeleteWebhookEndpointResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let id = convert::webhook_endpoint_id(&request.get_ref().id)?;
        let guard = self.write(caller).await?;
        self.webhooks
            .process(DeleteWebhookEndpoint { guard, id })
            .await?;
        Ok(Response::new(pb::DeleteWebhookEndpointResponse {}))
    }

    #[tracing::instrument(skip_all, err)]
    async fn rotate_webhook_secret(
        &self,
        request: Request<pb::RotateWebhookSecretRequest>,
    ) -> Result<Response<pb::RotateWebhookSecretResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let id = convert::webhook_endpoint_id(&request.get_ref().id)?;
        let guard = self.write(caller).await?;
        let secret = self
            .webhooks
            .process(RotateWebhookSecret { guard, id })
            .await?;
        Ok(Response::new(pb::RotateWebhookSecretResponse {
            secret: secret.as_str().to_owned(),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn send_test_webhook(
        &self,
        request: Request<pb::SendTestWebhookRequest>,
    ) -> Result<Response<pb::WebhookDelivery>, Status> {
        let caller = base::rpc::caller(&request)?;
        let id = convert::webhook_endpoint_id(&request.get_ref().id)?;
        let guard = self.write(caller).await?;
        let delivery = self.webhooks.process(SendTestWebhook { guard, id }).await?;
        Ok(Response::new(convert::webhook_delivery(delivery)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_webhook_deliveries(
        &self,
        request: Request<pb::ListWebhookDeliveriesRequest>,
    ) -> Result<Response<pb::ListWebhookDeliveriesResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let endpoint_id = convert::webhook_endpoint_id(&req.endpoint_id)?;
        let page = convert::page(req.page.as_ref())?;
        let guard = self.read(caller).await?;
        let deliveries = self
            .webhooks
            .process(ListWebhookDeliveries {
                guard,
                endpoint_id,
                page,
            })
            .await?;
        let next_page_token = convert::next_page_token(&deliveries);
        Ok(Response::new(pb::ListWebhookDeliveriesResponse {
            deliveries: deliveries
                .items
                .into_iter()
                .map(convert::webhook_delivery)
                .collect(),
            next_page_token,
        }))
    }
}
