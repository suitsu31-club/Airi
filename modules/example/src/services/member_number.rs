//! Member numbers: issuing one, and reading it.

use crate::entities::db::member_number::{FindMemberNumber, IssueMemberNumber, MemberNumberEntity};
use crate::permissions::ReadMemberNumbers;
use base::Error;
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::services::access::{Guard, MemberObject, SelfOr};
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};

/// The member itself, or a caller holding `example.member_numbers.read`.
pub type ReadNumberGuard = Guard<MemberObject, SelfOr<ReadMemberNumbers, MemberObject>>;

/// Issues and reads member numbers.
#[derive(Clone)]
pub struct MemberNumberService {
    db: Db<PgSource, ReadWrite>,
}

impl MemberNumberService {
    pub const fn new(db: Db<PgSource, ReadWrite>) -> Self {
        Self { db }
    }
}

/// Read the number of the member the guard is about.
pub struct GetNumber {
    pub guard: ReadNumberGuard,
}

impl Processor<GetNumber> for MemberNumberService {
    type Output = Option<MemberNumberEntity>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: GetNumber) -> Result<Self::Output, Error> {
        // The member comes from the proof, never from a second argument.
        let member_id = input.guard.subject().object.0;
        Ok(self.db.process(FindMemberNumber { member_id }).await?)
    }
}

/// Give `member` its number, or the one it has if this ran before; `None`
/// when the member is gone. Unguarded: only this module's hook calls it.
#[derive(Debug, Clone, Copy)]
pub struct IssueNumber {
    pub member: MemberId,
}

impl Processor<IssueNumber> for MemberNumberService {
    type Output = Option<MemberNumberEntity>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: IssueNumber) -> Result<Self::Output, Error> {
        Ok(self
            .db
            .process(IssueMemberNumber {
                member_id: input.member,
            })
            .await?)
    }
}
