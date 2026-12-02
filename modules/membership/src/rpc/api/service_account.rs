//! `app.membership.api.ServiceAccountService`.

use super::convert;
use crate::permissions::{ReadServiceAccounts, WriteServiceAccounts};
use crate::services::access::{Allowed, ServiceAccountObject};
use crate::services::resolver::PermissionResolver;
use crate::services::service_account::{
    ChangeServiceAccountUsername, CreateServiceAccount, DeleteServiceAccount, GetServiceAccount,
    ListServiceAccounts, ReinstateServiceAccount, RestoreServiceAccount, ServiceAccountId,
    ServiceAccountService, SuspendServiceAccount, UpdateServiceAccount,
};
use crate::utils::text::{VALID_DISPLAY_NAME, VALID_USERNAME};
use app_protobuf::membership::api as pb;
use app_protobuf::membership::api::service_account_service_server::ServiceAccountService as ServiceAccountApi;
use base::Error;
use base::rpc::guard;
use kanau::processor::Processor;
use rebac::Organization;
use tonic::{Request, Response, Status};

/// Service accounts over gRPC.
#[derive(Clone)]
pub struct ServiceAccountRpc {
    accounts: ServiceAccountService,
    resolver: PermissionResolver,
}

impl ServiceAccountRpc {
    pub const fn new(accounts: ServiceAccountService, resolver: PermissionResolver) -> Self {
        Self { accounts, resolver }
    }
}

fn account_id(text: &str) -> Result<ServiceAccountId, Error> {
    base::rpc::convert::uuid(text).map(ServiceAccountId)
}

type ReadGuard = Allowed<ReadServiceAccounts, ServiceAccountObject>;
type WriteGuard = Allowed<WriteServiceAccounts, ServiceAccountObject>;

#[tonic::async_trait]
impl ServiceAccountApi for ServiceAccountRpc {
    #[tracing::instrument(skip_all, err)]
    async fn create_service_account(
        &self,
        request: Request<pb::CreateServiceAccountRequest>,
    ) -> Result<Response<pb::ServiceAccount>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let username = convert::verified(&VALID_USERNAME, req.username)?;
        let display_name = convert::verified(&VALID_DISPLAY_NAME, req.display_name)?;
        let guard = guard::<_, Allowed<WriteServiceAccounts, Organization>>(
            &self.resolver,
            caller,
            Organization,
        )
        .await?;
        let account = self
            .accounts
            .process(CreateServiceAccount {
                guard,
                username,
                display_name,
            })
            .await?;
        Ok(Response::new(convert::service_account(account)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn get_service_account(
        &self,
        request: Request<pb::ServiceAccountIdRequest>,
    ) -> Result<Response<pb::ServiceAccount>, Status> {
        let caller = base::rpc::caller(&request)?;
        let id = account_id(&request.get_ref().service_account_id)?;
        let guard = guard::<_, ReadGuard>(&self.resolver, caller, ServiceAccountObject(id)).await?;
        let account = self.accounts.process(GetServiceAccount { guard }).await?;
        Ok(Response::new(convert::service_account(account)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_service_accounts(
        &self,
        request: Request<pb::ListServiceAccountsRequest>,
    ) -> Result<Response<pb::ListServiceAccountsResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let page = convert::page(req.page.as_ref())?;
        let state = req.state.map(convert::service_account_state).transpose()?;
        let query = Some(req.query).filter(|query| !query.is_empty());
        let guard = guard::<_, Allowed<ReadServiceAccounts, Organization>>(
            &self.resolver,
            caller,
            Organization,
        )
        .await?;
        let page = self
            .accounts
            .process(ListServiceAccounts {
                guard,
                page,
                state,
                query,
            })
            .await?;
        let next_page_token = convert::next_page_token(&page);
        Ok(Response::new(pb::ListServiceAccountsResponse {
            service_accounts: page
                .items
                .into_iter()
                .map(convert::service_account)
                .collect(),
            next_page_token,
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn update_service_account(
        &self,
        request: Request<pb::UpdateServiceAccountRequest>,
    ) -> Result<Response<pb::ServiceAccount>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let id = account_id(&req.service_account_id)?;
        let display_name = convert::verified(&VALID_DISPLAY_NAME, req.display_name)?;
        let guard =
            guard::<_, WriteGuard>(&self.resolver, caller, ServiceAccountObject(id)).await?;
        let account = self
            .accounts
            .process(UpdateServiceAccount {
                guard,
                display_name,
            })
            .await?;
        Ok(Response::new(convert::service_account(account)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn change_service_account_username(
        &self,
        request: Request<pb::ChangeServiceAccountUsernameRequest>,
    ) -> Result<Response<pb::ServiceAccount>, Status> {
        let caller = base::rpc::caller(&request)?;
        let req = request.into_inner();
        let id = account_id(&req.service_account_id)?;
        let username = convert::verified(&VALID_USERNAME, req.username)?;
        let guard =
            guard::<_, WriteGuard>(&self.resolver, caller, ServiceAccountObject(id)).await?;
        let account = self
            .accounts
            .process(ChangeServiceAccountUsername { guard, username })
            .await?;
        Ok(Response::new(convert::service_account(account)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn suspend_service_account(
        &self,
        request: Request<pb::ServiceAccountIdRequest>,
    ) -> Result<Response<pb::ServiceAccount>, Status> {
        let caller = base::rpc::caller(&request)?;
        let id = account_id(&request.get_ref().service_account_id)?;
        let guard =
            guard::<_, WriteGuard>(&self.resolver, caller, ServiceAccountObject(id)).await?;
        let account = self
            .accounts
            .process(SuspendServiceAccount { guard })
            .await?;
        Ok(Response::new(convert::service_account(account)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn reinstate_service_account(
        &self,
        request: Request<pb::ServiceAccountIdRequest>,
    ) -> Result<Response<pb::ServiceAccount>, Status> {
        let caller = base::rpc::caller(&request)?;
        let id = account_id(&request.get_ref().service_account_id)?;
        let guard =
            guard::<_, WriteGuard>(&self.resolver, caller, ServiceAccountObject(id)).await?;
        let account = self
            .accounts
            .process(ReinstateServiceAccount { guard })
            .await?;
        Ok(Response::new(convert::service_account(account)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn delete_service_account(
        &self,
        request: Request<pb::ServiceAccountIdRequest>,
    ) -> Result<Response<pb::ServiceAccount>, Status> {
        let caller = base::rpc::caller(&request)?;
        let id = account_id(&request.get_ref().service_account_id)?;
        let guard =
            guard::<_, WriteGuard>(&self.resolver, caller, ServiceAccountObject(id)).await?;
        let account = self
            .accounts
            .process(DeleteServiceAccount { guard })
            .await?;
        Ok(Response::new(convert::service_account(account)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn restore_service_account(
        &self,
        request: Request<pb::ServiceAccountIdRequest>,
    ) -> Result<Response<pb::ServiceAccount>, Status> {
        let caller = base::rpc::caller(&request)?;
        let id = account_id(&request.get_ref().service_account_id)?;
        let guard =
            guard::<_, WriteGuard>(&self.resolver, caller, ServiceAccountObject(id)).await?;
        let account = self
            .accounts
            .process(RestoreServiceAccount { guard })
            .await?;
        Ok(Response::new(convert::service_account(account)))
    }
}
