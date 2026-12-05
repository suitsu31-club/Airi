//! The `base.audit_record` table: the audit log, append-only. Records are
//! inserted by the logger hook (and with a setting's change, see
//! [`UpsertModuleConfig`](super::config::UpsertModuleConfig)) and deleted
//! only by the retention job.

use rebac::Subject;
use serde_json::Value;
use sqlx::PgConnection;
use std::net::IpAddr;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// A row of `base.audit_record`. `credential_id` is set only with an
/// `actor`; `details` is a JSON object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditRecordEntity {
    /// UUID v7: the log lists newest first by ID.
    pub id: Uuid,
    /// UTC.
    pub occurred_at: PrimitiveDateTime,
    /// `<module>.<object>.<verb>`.
    pub action: String,
    /// `None` for the system, an operator's CLI, or an unidentified visitor.
    pub actor: Option<Subject>,
    pub credential_id: Option<Uuid>,
    /// Whose account it concerns.
    pub subject: Option<Subject>,
    pub flow_id: Option<Uuid>,
    pub ip: Option<IpAddr>,
    /// At most 512 characters.
    pub user_agent: Option<String>,
    pub details: Value,
}

impl Entity for AuditRecordEntity {}

/// The `"<x>_kind"` text of `subject`.
pub(super) const fn kind(subject: Subject) -> &'static str {
    match subject {
        Subject::Member(_) => "member",
        Subject::ServiceAccount(_) => "service_account",
    }
}

/// The subject stored as `id` and `kind`; both are NULL or neither.
fn subject(id: Option<Uuid>, kind: Option<String>) -> Result<Option<Subject>, sqlx::Error> {
    match (id, kind.as_deref()) {
        (None, None) => Ok(None),
        (Some(id), Some("member")) => Ok(Some(Subject::Member(id))),
        (Some(id), Some("service_account")) => Ok(Some(Subject::ServiceAccount(id))),
        (_, kind) => Err(sqlx::Error::Decode(
            format!("bad audit subject kind {kind:?}").into(),
        )),
    }
}

/// A row as stored: each subject as an ID and a kind.
struct AuditRecordRow {
    id: Uuid,
    occurred_at: PrimitiveDateTime,
    action: String,
    actor_id: Option<Uuid>,
    actor_kind: Option<String>,
    credential_id: Option<Uuid>,
    subject_id: Option<Uuid>,
    subject_kind: Option<String>,
    flow_id: Option<Uuid>,
    ip: Option<IpAddr>,
    user_agent: Option<String>,
    details: Value,
}

impl TryFrom<AuditRecordRow> for AuditRecordEntity {
    type Error = sqlx::Error;

    fn try_from(row: AuditRecordRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.id,
            occurred_at: row.occurred_at,
            action: row.action,
            actor: subject(row.actor_id, row.actor_kind)?,
            credential_id: row.credential_id,
            subject: subject(row.subject_id, row.subject_kind)?,
            flow_id: row.flow_id,
            ip: row.ip,
            user_agent: row.user_agent,
            details: row.details,
        })
    }
}

/// Store `records`, skipping any whose ID is stored already (a redelivered
/// event). Outputs how many it stored.
#[derive(Debug, Clone)]
pub struct InsertAuditRecords {
    pub records: Vec<AuditRecordEntity>,
}

impl Query for InsertAuditRecords {
    type Effect = Write<AuditRecordEntity>;
}

impl Execute<PgSource> for InsertAuditRecords {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let records = self.records;
        let result = sqlx::query_file!(
            "sql/insert_audit_records.sql",
            &records.iter().map(|r| r.id).collect::<Vec<_>>(),
            &records.iter().map(|r| r.occurred_at).collect::<Vec<_>>(),
            &records.iter().map(|r| r.action.clone()).collect::<Vec<_>>(),
            &records
                .iter()
                .map(|r| r.actor.map(Subject::id))
                .collect::<Vec<_>>() as &[Option<Uuid>],
            &records
                .iter()
                .map(|r| r.actor.map(kind))
                .collect::<Vec<_>>() as &[Option<&str>],
            &records.iter().map(|r| r.credential_id).collect::<Vec<_>>() as &[Option<Uuid>],
            &records
                .iter()
                .map(|r| r.subject.map(Subject::id))
                .collect::<Vec<_>>() as &[Option<Uuid>],
            &records
                .iter()
                .map(|r| r.subject.map(kind))
                .collect::<Vec<_>>() as &[Option<&str>],
            &records.iter().map(|r| r.flow_id).collect::<Vec<_>>() as &[Option<Uuid>],
            &records.iter().map(|r| r.ip).collect::<Vec<_>>() as &[Option<IpAddr>],
            &records
                .iter()
                .map(|r| r.user_agent.clone())
                .collect::<Vec<_>>() as &[Option<String>],
            &records
                .iter()
                .map(|r| r.details.clone())
                .collect::<Vec<_>>(),
        )
        .execute(conn)
        .await?;
        Ok(result.rows_affected())
    }
}

/// Which records [`ListAuditRecords`] lists. Every set field must match.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditFilter {
    /// Records the subject with this ID acted in.
    pub actor: Option<Uuid>,
    /// Records about the subject with this ID.
    pub subject: Option<Uuid>,
    /// This action, or every action under it: `auth.sign_in` matches
    /// `auth.sign_in.failed`, not `auth.sign_in_x.failed`.
    pub action: Option<String>,
    /// UTC; inclusive.
    pub since: Option<PrimitiveDateTime>,
    /// UTC; exclusive.
    pub until: Option<PrimitiveDateTime>,
}

/// Up to `limit` records matching `filter` with an ID below `before`,
/// newest first.
#[derive(Debug, Clone)]
pub struct ListAuditRecords {
    pub filter: AuditFilter,
    pub before: Uuid,
    pub limit: i64,
}

impl Query for ListAuditRecords {
    type Effect = Read<AuditRecordEntity>;
}

impl Execute<PgSource> for ListAuditRecords {
    type Output = Vec<AuditRecordEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let filter = self.filter;
        sqlx::query_file_as!(
            AuditRecordRow,
            "sql/list_audit_records.sql",
            filter.actor,
            filter.subject,
            filter.action,
            filter.since,
            filter.until,
            self.before,
            self.limit,
        )
        .fetch_all(conn)
        .await?
        .into_iter()
        .map(AuditRecordEntity::try_from)
        .collect()
    }
}

/// Delete the records that happened before `occurred_before` (UTC).
/// Outputs how many were deleted.
#[derive(Debug, Clone, Copy)]
pub struct DeleteAuditRecordsBefore {
    pub occurred_before: PrimitiveDateTime,
}

impl Query for DeleteAuditRecordsBefore {
    type Effect = Write<AuditRecordEntity>;
}

impl Execute<PgSource> for DeleteAuditRecordsBefore {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let result = sqlx::query!(
            r#"DELETE FROM "base"."audit_record" WHERE "occurred_at" < $1"#,
            self.occurred_before
        )
        .execute(conn)
        .await?;
        Ok(result.rows_affected())
    }
}
