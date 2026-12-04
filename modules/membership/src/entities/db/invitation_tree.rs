//! The `membership.invitation_tree` table: who invited whom. A member an
//! invitation created has one row, naming the subject who created that
//! invitation, so the rows form a forest.

use crate::entities::db::invitation::InvitationId;
use crate::entities::db::member::MemberId;
use crate::entities::db::subject::{SubjectEntity, SubjectId, SubjectKind};
use sqlx::PgConnection;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// A row of `membership.invitation_tree`: `inviter` created the invitation
/// that created `invitee`. A member is the `invitee` of at most one row.
///
/// Purging the inviter or the invitee sets its side to `None` and keeps the
/// row; deleting the invitation sets `invitation_id` to `None`.
#[derive(Debug, Clone)]
pub struct InvitationTreeEntity {
    pub id: Uuid,
    pub inviter: Option<SubjectId>,
    pub invitee: Option<MemberId>,
    pub invitation_id: Option<InvitationId>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
}

impl Entity for InvitationTreeEntity {}

/// Record that `inviter` invited `invitee` with `invitation`. A member that
/// has a row already is a unique violation.
#[derive(Debug, Clone, Copy)]
pub struct InsertInvitationEdge {
    pub id: Uuid,
    pub inviter: SubjectId,
    pub invitee: MemberId,
    pub invitation: InvitationId,
}

impl Query for InsertInvitationEdge {
    type Effect = Write<InvitationTreeEntity>;
}

impl Execute<PgSource> for InsertInvitationEdge {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query!(
            r#"
            INSERT INTO "membership"."invitation_tree" ("id", "inviter", "invitee", "invitation_id")
            VALUES ($1, $2, $3, $4)
            "#,
            self.id,
            self.inviter as SubjectId,
            self.invitee as MemberId,
            self.invitation as InvitationId,
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

/// Delete the row of `invitee`, whose invitation is withdrawn before it
/// ever became active. Rows deleted: `0` or `1`.
#[derive(Debug, Clone, Copy)]
pub struct DeleteInvitationEdge {
    pub invitee: MemberId,
}

impl Query for DeleteInvitationEdge {
    type Effect = Write<InvitationTreeEntity>;
}

impl Execute<PgSource> for DeleteInvitationEdge {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"DELETE FROM "membership"."invitation_tree" WHERE "invitee" = $1"#,
            self.invitee as MemberId,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }
}

/// A row of the tree as listed, with the kind of its inviter.
#[derive(Debug, Clone)]
pub struct InvitationEdgeRow {
    pub id: Uuid,
    pub inviter: Option<SubjectId>,
    /// The kind of `inviter`.
    pub inviter_kind: Option<SubjectKind>,
    pub invitee: Option<MemberId>,
    pub invitation_id: Option<InvitationId>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
}

/// A page of the tree, newest first: the rows with an ID below `before`
/// (all when `None`), only those of `inviter` and of `invitee` when set.
#[derive(Debug, Clone, Copy)]
pub struct ListInvitationTreePage {
    pub inviter: Option<SubjectId>,
    pub invitee: Option<MemberId>,
    pub before: Option<Uuid>,
    pub limit: i64,
}

impl Query for ListInvitationTreePage {
    type Effect = (Read<InvitationTreeEntity>, Read<SubjectEntity>);
}

impl Execute<PgSource> for ListInvitationTreePage {
    type Output = Vec<InvitationEdgeRow>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            InvitationEdgeRow,
            "sql/list_invitation_tree_page.sql",
            self.inviter as Option<SubjectId>,
            self.invitee as Option<MemberId>,
            self.before,
            self.limit,
        )
        .fetch_all(conn)
        .await
    }
}
