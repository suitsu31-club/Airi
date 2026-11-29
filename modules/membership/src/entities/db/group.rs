//! The `membership.group` table: groups form a forest, one parent each and
//! at most 7 levels deep.

use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::Entity;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct GroupId(pub Uuid);

impl GroupId {
    /// A fresh, time-ordered ID.
    pub fn generate() -> Self {
        Self(Uuid::now_v7())
    }
}

/// A row of `membership.group`.
///
/// A group with child groups cannot be deleted; deleting a group removes its
/// memberships and the grants on it.
#[derive(Debug, Clone)]
pub struct GroupEntity {
    pub id: GroupId,
    /// Unique across all groups; the `/g/{slug}` path segment, with the
    /// username rule.
    pub slug: String,
    /// NFC.
    pub name: String,
    pub description: String,
    /// `None` for a top-level group.
    pub parent_id: Option<GroupId>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC.
    pub updated_at: PrimitiveDateTime,
}

impl Entity for GroupEntity {}
