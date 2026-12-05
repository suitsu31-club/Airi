//! Reading the audit log `base` keeps: the whole log, for administrators,
//! and a member's own activity.

use crate::permissions::ReadAuditLog;
use base::Error;
use base::entities::db::audit_record::{AuditFilter, AuditRecordEntity, ListAuditRecords};
use kanau::processor::Processor;
use membership::services::access::{Allowed, Guard, SubjectObject};
use membership::services::page::{Page, PageRequest};
use membership::services::resolver::PermissionResolver;
use rebac::{IsSelf, Organization};
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadOnly};

/// The caller may read the whole log.
pub type ReadAuditLogGuard = Guard<Organization, Allowed<ReadAuditLog, Organization>>;

/// The audit log, read only.
#[derive(Clone)]
pub struct AuditService {
    db: Db<PgSource, ReadOnly>,
}

impl AuditService {
    pub const fn new(db: Db<PgSource, ReadOnly>) -> Self {
        Self { db }
    }

    /// One page of the records matching `filter`, newest first.
    async fn list(
        &self,
        filter: AuditFilter,
        page: &PageRequest,
    ) -> Result<Page<AuditRecordEntity>, Error> {
        let rows = self
            .db
            .process(ListAuditRecords {
                filter,
                before: page.after.unwrap_or(Uuid::max()),
                limit: page.limit(),
            })
            .await?;
        Ok(Page::from_rows(page, rows, |record| record.id))
    }
}

/// One page of any records matching `filter`, newest first.
pub struct ListAuditLog {
    pub guard: ReadAuditLogGuard,
    pub filter: AuditFilter,
    pub page: PageRequest,
}

/// One page of the records about the caller, newest first.
pub struct ListOwnActivity {
    pub guard: Guard<SubjectObject, IsSelf<PermissionResolver>>,
    pub page: PageRequest,
}

impl Processor<ListAuditLog> for AuditService {
    type Output = Page<AuditRecordEntity>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ListAuditLog) -> Result<Page<AuditRecordEntity>, Error> {
        self.list(input.filter, &input.page).await
    }
}

impl Processor<ListOwnActivity> for AuditService {
    type Output = Page<AuditRecordEntity>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ListOwnActivity) -> Result<Page<AuditRecordEntity>, Error> {
        let filter = AuditFilter {
            subject: Some(input.guard.subject().object.0.id()),
            ..AuditFilter::default()
        };
        self.list(filter, &input.page).await
    }
}
