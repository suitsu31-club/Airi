//! The `notification.delivery` table: one row per kind occurrence,
//! recipient and channel, so that a notice reaches each recipient on each
//! channel at most once.
//!
//! A row is inserted `pending` under its [`DeliveryKey`]; the rendered
//! message is stored in it before the channel sends it, so a retry sends the
//! same bytes; then it ends `done` or `skipped`.

use membership::entities::db::subject::{SubjectId, SubjectKind, subject_id, subject_kind};
use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::postgres::{PgArgumentBuffer, PgTypeInfo, PgValueRef};
use sqlx::{Decode, Encode, PgConnection, Postgres, Type};
use std::fmt::{self, Debug, Formatter};
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Write};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct DeliveryId(pub Uuid);

impl DeliveryId {
    /// A fresh, time-ordered ID.
    pub fn generate() -> Self {
        Self(Uuid::now_v7())
    }
}

/// Identifies one delivery: a kind occurrence, to one recipient, on one
/// channel. Derived by [`DeliveryKey::derive`]; stored as 32 bytes.
#[derive(Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct DeliveryKey([u8; 32]);

impl Debug for DeliveryKey {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("DeliveryKey(")?;
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        f.write_str(")")
    }
}

/// Domain of the [`DeliveryKey`] hash. Change the version whenever the
/// hashed fields change.
const DELIVERY_KEY_CONTEXT: &str = "Airi notification.delivery v1";

impl DeliveryKey {
    /// The hash of the kind, the identity of its occurrence, the recipient
    /// and the channel. Never of the rendered content: locale, addresses and
    /// templates are read at delivery time and may change between retries.
    pub fn derive(kind: &str, identity: &[u8], subject: rebac::Subject, channel: &str) -> Self {
        let mut hasher = blake3::Hasher::new_derive_key(DELIVERY_KEY_CONTEXT);
        // Variable-length fields are length-prefixed, so bytes can't move
        // from one field to its neighbour without changing the key.
        let mut field = |bytes: &[u8]| {
            hasher.update(&(bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        };
        field(kind.as_bytes());
        field(identity);
        // Tagged, so a member and a service account with the same ID differ.
        let tag: u8 = match subject {
            rebac::Subject::Member(_) => 0,
            rebac::Subject::ServiceAccount(_) => 1,
        };
        hasher.update(&[tag]);
        hasher.update(subject.id().as_bytes());
        hasher.update(&(channel.len() as u64).to_le_bytes());
        hasher.update(channel.as_bytes());
        Self(*hasher.finalize().as_bytes())
    }
}

/// How far a delivery got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryStatus {
    /// Not handed to the channel yet, or the channel failed.
    Pending,
    /// The channel accepted the message.
    Done,
    /// The channel had nowhere to deliver (e.g. no usable address); never
    /// retried.
    Skipped,
}

impl DeliveryStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Done => "done",
            Self::Skipped => "skipped",
        }
    }
}

impl Type<Postgres> for DeliveryStatus {
    fn type_info() -> PgTypeInfo {
        <&str as Type<Postgres>>::type_info()
    }

    fn compatible(ty: &PgTypeInfo) -> bool {
        <&str as Type<Postgres>>::compatible(ty)
    }
}

impl Encode<'_, Postgres> for DeliveryStatus {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        <&str as Encode<Postgres>>::encode(self.as_str(), buf)
    }
}

impl<'r> Decode<'r, Postgres> for DeliveryStatus {
    fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
        match <&str as Decode<Postgres>>::decode(value)? {
            "pending" => Ok(Self::Pending),
            "done" => Ok(Self::Done),
            "skipped" => Ok(Self::Skipped),
            other => Err(format!("unknown delivery status {other:?}").into()),
        }
    }
}

/// A channel's rendered message as JSON. Its `Debug` shows nothing:
/// messages carry sign-in links and codes and must not reach the logs.
#[derive(Clone, PartialEq, sqlx::Type)]
#[sqlx(transparent)]
pub struct StoredMessage(pub serde_json::Value);

impl Debug for StoredMessage {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("StoredMessage(..)")
    }
}

/// A row of `notification.delivery`. `finished_at` is set exactly when
/// `status` is not `Pending`.
#[derive(Debug, Clone)]
pub struct DeliveryEntity {
    pub id: DeliveryId,
    /// Unique: inserting a delivery under a key that is already used returns
    /// the stored row instead.
    pub delivery_key: DeliveryKey,
    /// `NotificationKind::KEY`.
    pub kind: String,
    pub subject_id: SubjectId,
    pub subject_kind: SubjectKind,
    /// `Channel::KEY`.
    pub channel: String,
    pub status: DeliveryStatus,
    /// `None` until rendered, and again once the retention job deleted it.
    pub message: Option<StoredMessage>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC.
    pub finished_at: Option<PrimitiveDateTime>,
}

impl Entity for DeliveryEntity {}

/// Insert a pending delivery, unless one with the same key exists. Outputs
/// the stored row either way.
#[derive(Debug)]
pub struct InsertDelivery {
    pub id: DeliveryId,
    pub key: DeliveryKey,
    pub kind: &'static str,
    pub subject: rebac::Subject,
    pub channel: &'static str,
}

impl Query for InsertDelivery {
    type Effect = Write<DeliveryEntity>;
}

impl Execute<PgSource> for InsertDelivery {
    type Output = DeliveryEntity;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let created = sqlx::query_file_as!(
            DeliveryEntity,
            "sql/insert_delivery.sql",
            self.id as DeliveryId,
            self.key as DeliveryKey,
            self.kind,
            subject_id(self.subject) as SubjectId,
            subject_kind(self.subject) as SubjectKind,
            self.channel,
        )
        .fetch_optional(&mut *conn)
        .await?;
        if let Some(delivery) = created {
            return Ok(delivery);
        }

        // A separate statement: the insert's snapshot predates a conflicting
        // row committed by a concurrent request, this one sees it.
        sqlx::query_as!(
            DeliveryEntity,
            r#"
            SELECT
                "id" AS "id: DeliveryId",
                "delivery_key" AS "delivery_key: DeliveryKey",
                "kind",
                "subject_id" AS "subject_id: SubjectId",
                "subject_kind" AS "subject_kind: SubjectKind",
                "channel",
                "status" AS "status: DeliveryStatus",
                "message" AS "message: StoredMessage",
                "created_at",
                "finished_at"
            FROM "notification"."delivery"
            WHERE "delivery_key" = $1
            "#,
            self.key as DeliveryKey,
        )
        .fetch_one(conn)
        .await
    }
}

/// Store the rendered message of a delivery, unless one is stored already.
/// Outputs the stored message: `message`, or the one stored before it.
#[derive(Debug)]
pub struct StoreDeliveryMessage {
    pub id: DeliveryId,
    pub message: StoredMessage,
}

impl Query for StoreDeliveryMessage {
    type Effect = Write<DeliveryEntity>;
}

impl Execute<PgSource> for StoreDeliveryMessage {
    type Output = StoredMessage;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_scalar!(
            r#"
            UPDATE "notification"."delivery" SET "message" = COALESCE("message", $2)
            WHERE "id" = $1
            RETURNING "message" AS "message!: StoredMessage"
            "#,
            self.id as DeliveryId,
            self.message as StoredMessage,
        )
        .fetch_one(conn)
        .await
    }
}

/// `pending` → `status`, now. Outputs whether the delivery was pending.
#[derive(Debug, Clone, Copy)]
pub struct FinishDelivery {
    pub id: DeliveryId,
    pub status: DeliveryStatus,
}

impl Query for FinishDelivery {
    type Effect = Write<DeliveryEntity>;
}

impl Execute<PgSource> for FinishDelivery {
    type Output = bool;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let result = sqlx::query!(
            r#"
            UPDATE "notification"."delivery"
            SET "status" = $2, "finished_at" = (now() AT TIME ZONE 'UTC')
            WHERE "id" = $1 AND "status" = 'pending'
            "#,
            self.id as DeliveryId,
            self.status as DeliveryStatus,
        )
        .execute(conn)
        .await?;
        Ok(result.rows_affected() > 0)
    }
}

/// Delete the rendered messages of finished deliveries created before
/// `created_before` (UTC). Pending deliveries keep theirs: rendering again
/// could change the content and defeat the channel's deduplication. Outputs
/// how many messages were deleted.
#[derive(Debug, Clone, Copy)]
pub struct DeleteDeliveryMessagesBefore {
    pub created_before: PrimitiveDateTime,
}

impl Query for DeleteDeliveryMessagesBefore {
    type Effect = Write<DeliveryEntity>;
}

impl Execute<PgSource> for DeleteDeliveryMessagesBefore {
    type Output = u64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let result = sqlx::query!(
            r#"
            UPDATE "notification"."delivery" SET "message" = NULL
            WHERE "created_at" < $1 AND "message" IS NOT NULL AND "status" <> 'pending'
            "#,
            self.created_before,
        )
        .execute(conn)
        .await?;
        Ok(result.rows_affected())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rebac::Subject;

    const ID: Uuid = Uuid::from_u128(1);

    fn key(kind: &str, identity: &[u8], subject: Subject, channel: &str) -> DeliveryKey {
        DeliveryKey::derive(kind, identity, subject, channel)
    }

    #[test]
    fn the_same_delivery_gets_the_same_key() {
        assert_eq!(
            key("k", b"i", Subject::Member(ID), "email"),
            key("k", b"i", Subject::Member(ID), "email"),
        );
    }

    #[test]
    fn every_field_changes_the_key() {
        let base = key("k", b"i", Subject::Member(ID), "email");
        assert_ne!(base, key("k2", b"i", Subject::Member(ID), "email"));
        assert_ne!(base, key("k", b"i2", Subject::Member(ID), "email"));
        assert_ne!(
            base,
            key("k", b"i", Subject::Member(Uuid::from_u128(2)), "email")
        );
        assert_ne!(base, key("k", b"i", Subject::Member(ID), "inbox"));
    }

    #[test]
    fn a_member_and_a_service_account_with_one_id_differ() {
        assert_ne!(
            key("k", b"i", Subject::Member(ID), "email"),
            key("k", b"i", Subject::ServiceAccount(ID), "email"),
        );
    }

    #[test]
    fn bytes_moved_between_fields_change_the_key() {
        assert_ne!(
            key("k", b"ab", Subject::Member(ID), "email"),
            key("ka", b"b", Subject::Member(ID), "email"),
        );
    }
}
