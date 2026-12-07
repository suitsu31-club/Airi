//! `app.example.api.MemberNumberService`.

use crate::permissions::ReadMemberNumbers;
use crate::services::member_number::{GetNumber, MemberNumberService};
use app_protobuf::example::api as pb;
use app_protobuf::example::api::member_number_service_server::MemberNumberService as MemberNumberApi;
use base::Error;
use base::rpc::convert::{timestamp, uuid};
use base::rpc::guard;
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::services::access::{MemberObject, SelfOr};
use membership::services::resolver::PermissionResolver;
use rebac::Subject;
use tonic::{Request, Response, Status};

/// Member numbers over gRPC.
#[derive(Clone)]
pub struct MemberNumberRpc {
    numbers: MemberNumberService,
    resolver: PermissionResolver,
}

impl MemberNumberRpc {
    pub const fn new(numbers: MemberNumberService, resolver: PermissionResolver) -> Self {
        Self { numbers, resolver }
    }
}

#[tonic::async_trait]
impl MemberNumberApi for MemberNumberRpc {
    #[tracing::instrument(skip_all, err)]
    async fn get_member_number(
        &self,
        request: Request<pb::GetMemberNumberRequest>,
    ) -> Result<Response<pb::GetMemberNumberResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let member = match request.get_ref().member_id.as_deref() {
            Some(id) if !id.is_empty() => MemberId(uuid(id)?),
            _ => match caller.subject() {
                Subject::Member(id) => MemberId(id),
                // A service account has no member number.
                Subject::ServiceAccount(_) => return Err(Error::InvalidInput.into()),
            },
        };
        let guard = guard::<_, SelfOr<ReadMemberNumbers, MemberObject>>(
            &self.resolver,
            caller,
            MemberObject(member),
        )
        .await?;
        let found = self.numbers.process(GetNumber { guard }).await?;
        Ok(Response::new(pb::GetMemberNumberResponse {
            member_number: found.map(|row| pb::MemberNumber {
                member_id: row.member_id.0.to_string(),
                number: row.number,
                issued_at: Some(timestamp(row.issued_at)),
            }),
        }))
    }
}
