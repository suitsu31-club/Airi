//! The `membership.contact_address` table: a member's email addresses.
//! Email is a contact attribute, not the identity.

use crate::entities::db::member::MemberId;
use time::PrimitiveDateTime;
use type_safe_data::mail::EmailAddress;
use uuid::Uuid;
use wakuwaku::entity::Entity;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct ContactAddressId(pub Uuid);

impl ContactAddressId {
    /// A fresh, time-ordered ID.
    pub fn generate() -> Self {
        Self(Uuid::now_v7())
    }
}

/// A row of `membership.contact_address`.
///
/// Addresses compare without case: a member has each address once, a
/// verified address belongs to one member only, and a member has at most one
/// primary address.
#[derive(Debug, Clone)]
pub struct ContactAddressEntity {
    pub id: ContactAddressId,
    pub member_id: MemberId,
    pub address: EmailAddress,
    pub verified: bool,
    pub is_primary: bool,
    /// UTC.
    pub created_at: PrimitiveDateTime,
}

impl Entity for ContactAddressEntity {}
