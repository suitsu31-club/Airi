//! The `membership.subject` table: everything that can join a group or hold
//! a grant, a member or a service account. Deleting a row purges its member
//! or service account and every row keyed by it.

use crate::entities::db::member::MemberEntity;
use crate::entities::db::service_account::ServiceAccountEntity;
use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::postgres::{PgArgumentBuffer, PgTypeInfo, PgValueRef};
use sqlx::{Decode, Encode, PgConnection, Postgres, Type};
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// The ID of a subject; also the ID of its member or service account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct SubjectId(pub Uuid);

/// Whether a subject is a member or a service account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SubjectKind {
    Member,
    ServiceAccount,
}

impl SubjectKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Member => "member",
            Self::ServiceAccount => "service_account",
        }
    }
}

impl Type<Postgres> for SubjectKind {
    fn type_info() -> PgTypeInfo {
        <&str as Type<Postgres>>::type_info()
    }

    fn compatible(ty: &PgTypeInfo) -> bool {
        <&str as Type<Postgres>>::compatible(ty)
    }
}

impl Encode<'_, Postgres> for SubjectKind {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        <&str as Encode<Postgres>>::encode(self.as_str(), buf)
    }
}

impl<'r> Decode<'r, Postgres> for SubjectKind {
    fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
        match <&str as Decode<Postgres>>::decode(value)? {
            "member" => Ok(Self::Member),
            "service_account" => Ok(Self::ServiceAccount),
            other => Err(format!("unknown subject kind {other:?}").into()),
        }
    }
}

/// A row of `membership.subject`. A [`Member`](SubjectKind::Member) has a
/// `membership.member` row with the same ID, a
/// [`ServiceAccount`](SubjectKind::ServiceAccount) a
/// `membership.service_account` row.
#[derive(Debug, Clone)]
pub struct SubjectEntity {
    pub id: SubjectId,
    pub kind: SubjectKind,
}

impl Entity for SubjectEntity {}

/// The row ID of `subject`.
pub const fn subject_id(subject: rebac::Subject) -> SubjectId {
    SubjectId(subject.id())
}

/// The kind of `subject`.
pub const fn subject_kind(subject: rebac::Subject) -> SubjectKind {
    match subject {
        rebac::Subject::Member(_) => SubjectKind::Member,
        rebac::Subject::ServiceAccount(_) => SubjectKind::ServiceAccount,
    }
}

/// The subject a row names.
pub const fn subject_of(id: SubjectId, kind: SubjectKind) -> rebac::Subject {
    match kind {
        SubjectKind::Member => rebac::Subject::Member(id.0),
        SubjectKind::ServiceAccount => rebac::Subject::ServiceAccount(id.0),
    }
}

/// Whether `subject` exists, has that kind, and its member or service
/// account is `active`. `false` for an unknown subject.
#[derive(Debug)]
pub struct SubjectIsActive {
    pub subject: rebac::Subject,
}

impl Query for SubjectIsActive {
    type Effect = (
        Read<SubjectEntity>,
        Read<MemberEntity>,
        Read<ServiceAccountEntity>,
    );
}

impl Execute<PgSource> for SubjectIsActive {
    type Output = bool;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let row = sqlx::query_file!(
            "sql/subject_is_active.sql",
            subject_id(self.subject) as SubjectId,
            subject_kind(self.subject) as SubjectKind,
        )
        .fetch_one(conn)
        .await?;
        Ok(row.active)
    }
}

/// Add a subject; its member or service account row follows in the same
/// transaction.
#[derive(Debug, Clone, Copy)]
pub struct InsertSubject {
    pub id: SubjectId,
    pub kind: SubjectKind,
}

impl Query for InsertSubject {
    type Effect = Write<SubjectEntity>;
}

impl Execute<PgSource> for InsertSubject {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query!(
            r#"INSERT INTO "membership"."subject" ("id", "kind") VALUES ($1, $2)"#,
            self.id as SubjectId,
            self.kind as SubjectKind,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

/// Delete a subject, and through the cascade its member or service account
/// and every row keyed by it. Rows deleted: `0` if it doesn't exist.
#[derive(Debug, Clone, Copy)]
pub struct DeleteSubject {
    pub id: SubjectId,
}

impl Query for DeleteSubject {
    type Effect = Write<SubjectEntity>;
}

impl Execute<PgSource> for DeleteSubject {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"DELETE FROM "membership"."subject" WHERE "id" = $1"#,
            self.id as SubjectId,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}
