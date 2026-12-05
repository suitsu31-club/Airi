//! `app.auth.api.ContactVerificationService`.

use super::convert::own;
use crate::services::email_code::{
    EmailCodeService, RequestContactVerification, VerifyContactAddress, VerifyContactLink,
};
use app_protobuf::auth::api as pb;
use app_protobuf::auth::api::contact_verification_service_server::ContactVerificationService as ContactVerificationApi;
use base::Error;
use base::rpc::convert::timestamp;
use base::rpc::guard;
use kanau::processor::Processor;
use membership::services::member::ContactAddressId;
use membership::services::resolver::PermissionResolver;
use rebac::IsSelf;
use tonic::{Request, Response, Status};

type Res = PermissionResolver;

/// Verifying the caller's contact addresses over gRPC.
#[derive(Clone)]
pub struct ContactVerificationRpc {
    codes: EmailCodeService,
    resolver: PermissionResolver,
}

impl ContactVerificationRpc {
    pub const fn new(codes: EmailCodeService, resolver: PermissionResolver) -> Self {
        Self { codes, resolver }
    }
}

/// A contact address ID as the wire carries it.
fn address_id(id: &str) -> Result<ContactAddressId, Error> {
    id.parse()
        .map(ContactAddressId)
        .map_err(|_| Error::InvalidInput)
}

#[tonic::async_trait]
impl ContactVerificationApi for ContactVerificationRpc {
    #[tracing::instrument(skip_all, err)]
    async fn request_contact_verification(
        &self,
        request: Request<pb::RequestContactVerificationRequest>,
    ) -> Result<Response<pb::RequestContactVerificationResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = own(&caller)?;
        let address = address_id(&request.into_inner().contact_address_id)?;
        let guard = guard::<_, IsSelf<Res>>(&self.resolver, caller, member).await?;
        let expires_at = self
            .codes
            .process(RequestContactVerification { guard, address })
            .await?;
        Ok(Response::new(pb::RequestContactVerificationResponse {
            expires_at: Some(timestamp(expires_at)),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn verify_contact_address(
        &self,
        request: Request<pb::VerifyContactAddressRequest>,
    ) -> Result<Response<pb::VerifyContactAddressResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = own(&caller)?;
        let request = request.into_inner();
        let address = address_id(&request.contact_address_id)?;
        let guard = guard::<_, IsSelf<Res>>(&self.resolver, caller, member).await?;
        self.codes
            .process(VerifyContactAddress {
                guard,
                address,
                code: request.code,
            })
            .await?;
        Ok(Response::new(pb::VerifyContactAddressResponse {}))
    }

    #[tracing::instrument(skip_all, err)]
    async fn verify_contact_link(
        &self,
        request: Request<pb::VerifyContactLinkRequest>,
    ) -> Result<Response<pb::VerifyContactLinkResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = own(&caller)?;
        let guard = guard::<_, IsSelf<Res>>(&self.resolver, caller, member).await?;
        let address = self
            .codes
            .process(VerifyContactLink {
                guard,
                link: request.into_inner().link,
            })
            .await?;
        Ok(Response::new(pb::VerifyContactLinkResponse {
            contact_address_id: address.0.to_string(),
        }))
    }
}
