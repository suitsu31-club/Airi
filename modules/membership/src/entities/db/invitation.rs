//! The `membership.invitation` table: invitations, each a bearer token
//! (stored as its [`TokenHash`]) that lets someone create their directory
//! entry.

use crate::entities::db::group::{GroupEntity, GroupId};
use crate::entities::db::member::{MemberEntity, MemberId, MemberState};
use crate::entities::db::service_account::ServiceAccountEntity;
use crate::entities::db::subject::{SubjectEntity, SubjectId, SubjectKind};
use crate::utils::token::TokenHash;
use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::postgres::{PgArgumentBuffer, PgTypeInfo, PgValueRef};
use sqlx::{Decode, Encode, PgConnection, Postgres, Type};
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct InvitationId(pub Uuid);

impl InvitationId {
    /// A fresh, time-ordered ID.
    pub fn generate() -> Self {
        Self(Uuid::now_v7())
    }
}

/// What an invitation is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvitationKind {
    /// For one person, usually sent by email. Its invited member is created
    /// with it.
    Individual,
    /// A link to share publicly: each redemption creates a member who joins
    /// its group.
    Public,
}

impl InvitationKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Individual => "individual",
            Self::Public => "public",
        }
    }
}

impl Type<Postgres> for InvitationKind {
    fn type_info() -> PgTypeInfo {
        <&str as Type<Postgres>>::type_info()
    }

    fn compatible(ty: &PgTypeInfo) -> bool {
        <&str as Type<Postgres>>::compatible(ty)
    }
}

impl Encode<'_, Postgres> for InvitationKind {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        <&str as Encode<Postgres>>::encode(self.as_str(), buf)
    }
}

impl<'r> Decode<'r, Postgres> for InvitationKind {
    fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
        match <&str as Decode<Postgres>>::decode(value)? {
            "individual" => Ok(Self::Individual),
            "public" => Ok(Self::Public),
            other => Err(format!("unknown invitation kind {other:?}").into()),
        }
    }
}

/// A row of `membership.invitation`.
///
/// An [`Individual`](InvitationKind::Individual) invitation has a
/// `member_id` and no `group_id`, `max_uses` or `revoked_at`, and its
/// `use_count` is 0; a [`Public`](InvitationKind::Public) one has a
/// `group_id` and no `member_id`. `use_count` never exceeds `max_uses`.
/// Deleting the member of an individual invitation, or the group of a
/// public one, deletes it.
#[derive(Debug, Clone)]
pub struct InvitationEntity {
    pub id: InvitationId,
    pub kind: InvitationKind,
    /// Unique.
    pub token_hash: TokenHash,
    /// The member or service account who created it; `None` once it is
    /// purged.
    pub created_by: Option<SubjectId>,
    /// An individual invitation's invited member; unique.
    pub member_id: Option<MemberId>,
    /// The group a public invitation's members join.
    pub group_id: Option<GroupId>,
    /// How many members a public invitation may create, at least 1; `None`
    /// for no limit.
    pub max_uses: Option<i32>,
    /// How many members a public invitation created.
    pub use_count: i32,
    /// UTC; redemption is refused from then on.
    pub expires_at: PrimitiveDateTime,
    /// UTC; when a public invitation was revoked.
    pub revoked_at: Option<PrimitiveDateTime>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
}

impl Entity for InvitationEntity {}

/// Add an invitation. A taken `token_hash`, or a member that has an
/// invitation already, is a unique violation; an unknown member, group or
/// creator a foreign key violation.
#[derive(Debug)]
pub struct InsertInvitation {
    pub id: InvitationId,
    pub kind: InvitationKind,
    pub token_hash: TokenHash,
    pub created_by: SubjectId,
    pub member: Option<MemberId>,
    pub group: Option<GroupId>,
    pub max_uses: Option<i32>,
    /// UTC.
    pub expires_at: PrimitiveDateTime,
}

impl Query for InsertInvitation {
    type Effect = Write<InvitationEntity>;
}

impl Execute<PgSource> for InsertInvitation {
    type Output = InvitationEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            InvitationEntity,
            r#"
            INSERT INTO "membership"."invitation"
                ("id", "kind", "token_hash", "created_by", "member_id", "group_id", "max_uses",
                 "expires_at")
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
            RETURNING
                "id" AS "id: InvitationId", "kind" AS "kind: InvitationKind",
                "token_hash" AS "token_hash: TokenHash", "created_by" AS "created_by: SubjectId",
                "member_id" AS "member_id: MemberId", "group_id" AS "group_id: GroupId",
                "max_uses", "use_count", "expires_at", "revoked_at", "created_at"
            "#,
            self.id as InvitationId,
            self.kind as InvitationKind,
            self.token_hash as TokenHash,
            self.created_by as SubjectId,
            self.member as Option<MemberId>,
            self.group as Option<GroupId>,
            self.max_uses,
            self.expires_at,
        )
        .fetch_one(conn)
        .await
    }
}

/// One invitation; `None` if it doesn't exist.
#[derive(Debug, Clone, Copy)]
pub struct FindInvitation {
    pub id: InvitationId,
}

impl Query for FindInvitation {
    type Effect = Read<InvitationEntity>;
}

impl Execute<PgSource> for FindInvitation {
    type Output = Option<InvitationEntity>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_as!(
            InvitationEntity,
            r#"
            SELECT
                "id" AS "id: InvitationId", "kind" AS "kind: InvitationKind",
                "token_hash" AS "token_hash: TokenHash", "created_by" AS "created_by: SubjectId",
                "member_id" AS "member_id: MemberId", "group_id" AS "group_id: GroupId",
                "max_uses", "use_count", "expires_at", "revoked_at", "created_at"
            FROM "membership"."invitation"
            WHERE "id" = $1
            "#,
            self.id as InvitationId,
        )
        .fetch_optional(conn)
        .await
    }
}

/// Take one use of a public invitation that is unrevoked, unexpired at
/// `now` and not used up; `false` if it isn't.
#[derive(Debug, Clone, Copy)]
pub struct UsePublicInvitation {
    pub id: InvitationId,
    /// UTC.
    pub now: PrimitiveDateTime,
}

impl Query for UsePublicInvitation {
    type Effect = Write<InvitationEntity>;
}

impl Execute<PgSource> for UsePublicInvitation {
    type Output = bool;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let used = sqlx::query_file!(
            "sql/use_public_invitation.sql",
            self.id as InvitationId,
            self.now,
        )
        .fetch_optional(conn)
        .await?;
        Ok(used.is_some())
    }
}

/// Mark a public invitation revoked at `at` (UTC); `false` if no unrevoked
/// public invitation has that ID.
#[derive(Debug, Clone, Copy)]
pub struct RevokePublicInvitation {
    pub id: InvitationId,
    pub at: PrimitiveDateTime,
}

impl Query for RevokePublicInvitation {
    type Effect = Write<InvitationEntity>;
}

impl Execute<PgSource> for RevokePublicInvitation {
    type Output = bool;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let done = sqlx::query!(
            r#"
            UPDATE "membership"."invitation" SET "revoked_at" = $2
            WHERE "id" = $1 AND "kind" = 'public' AND "revoked_at" IS NULL
            "#,
            self.id as InvitationId,
            self.at,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected() > 0)
    }
}

/// An invitation with what redeeming it, and the page that offers it, need.
#[derive(Debug, Clone)]
pub struct RedeemableInvitation {
    pub id: InvitationId,
    pub kind: InvitationKind,
    /// `None` once the creator is purged.
    pub created_by: Option<SubjectId>,
    /// The kind of `created_by`.
    pub created_by_kind: Option<SubjectKind>,
    /// The display name of `created_by`, a member's or a service account's.
    pub inviter_name: Option<String>,
    /// An individual invitation's member.
    pub member_id: Option<MemberId>,
    /// The state of `member_id`.
    pub member_state: Option<MemberState>,
    /// The username of `member_id`: the one the invitation fixed.
    pub member_username: Option<String>,
    /// The display name of `member_id`: the one the invitation set.
    pub member_display_name: Option<String>,
    /// A public invitation's group.
    pub group_id: Option<GroupId>,
    /// The name of `group_id`.
    pub group_name: Option<String>,
    pub max_uses: Option<i32>,
    pub use_count: i32,
    /// UTC.
    pub expires_at: PrimitiveDateTime,
    /// UTC.
    pub revoked_at: Option<PrimitiveDateTime>,
}

/// The invitation whose token hashes to `token_hash`, whatever its state;
/// `None` if there is none.
#[derive(Debug, Clone, Copy)]
pub struct FindInvitationByToken {
    pub token_hash: TokenHash,
}

impl Query for FindInvitationByToken {
    type Effect = (
        Read<InvitationEntity>,
        Read<SubjectEntity>,
        Read<MemberEntity>,
        Read<ServiceAccountEntity>,
        Read<GroupEntity>,
    );
}

impl Execute<PgSource> for FindInvitationByToken {
    type Output = Option<RedeemableInvitation>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            RedeemableInvitation,
            "sql/find_invitation_by_token.sql",
            self.token_hash as TokenHash,
        )
        .fetch_optional(conn)
        .await
    }
}

/// An invitation as the directory lists it.
#[derive(Debug, Clone)]
pub struct InvitationListRow {
    pub id: InvitationId,
    pub kind: InvitationKind,
    pub created_by: Option<SubjectId>,
    /// The kind of `created_by`.
    pub created_by_kind: Option<SubjectKind>,
    pub member_id: Option<MemberId>,
    /// The state of `member_id`.
    pub member_state: Option<MemberState>,
    pub group_id: Option<GroupId>,
    pub max_uses: Option<i32>,
    pub use_count: i32,
    /// UTC.
    pub expires_at: PrimitiveDateTime,
    /// UTC.
    pub revoked_at: Option<PrimitiveDateTime>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
}

/// A page of invitations, newest first: those with an ID below `before`
/// (all when `None`).
#[derive(Debug, Clone, Copy)]
pub struct ListInvitationsPage {
    pub before: Option<InvitationId>,
    pub limit: i64,
}

impl Query for ListInvitationsPage {
    type Effect = (
        Read<InvitationEntity>,
        Read<SubjectEntity>,
        Read<MemberEntity>,
    );
}

impl Execute<PgSource> for ListInvitationsPage {
    type Output = Vec<InvitationListRow>;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file_as!(
            InvitationListRow,
            "sql/list_invitations_page.sql",
            self.before as Option<InvitationId>,
            self.limit,
        )
        .fetch_all(conn)
        .await
    }
}
