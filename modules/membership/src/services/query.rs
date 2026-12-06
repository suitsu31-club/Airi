//! `MembershipQueryService`: unguarded reads for other modules.
//!
//! **Internal only.** It takes no permission proof and is never exposed
//! over RPC: other modules' services and hooks call it when no caller
//! exists, e.g. `notification` looking up a notice's recipient, or `auth`
//! finding the member a visitor signs in as. Anything a caller asks for
//! goes through the guarded services instead.

use crate::entities::db::contact_address::{
    ContactAddressEntity, ContactAddressId, ListContactAddresses,
};
use crate::entities::db::grant::{
    OrganizationPermissionHolders, SubjectHoldsAnyRole, SubjectRoles,
};
use crate::entities::db::group::{GroupId, GroupSlug, GroupSlugs};
use crate::entities::db::group_membership::EffectiveGroups;
use crate::entities::db::join_request::JoinRequestApprovers;
use crate::entities::db::member::{
    FindActiveMemberByIdentifier, FindMember, MemberId, MemberState,
};
use crate::entities::db::role::{ExistingRoles, RoleId, RoleNames};
use crate::entities::db::service_account::{
    FindServiceAccount, ServiceAccountId, ServiceAccountState,
};
use crate::entities::db::subject::subject_id;
use crate::permissions::{WriteGroupMembers, WriteGroups};
use crate::services::member::ContactAddressView;
use crate::utils::time::utc;
use anyhow::anyhow;
use base::Error;
use kanau::processor::Processor;
use rebac::{PermissionSpec, Subject};
use std::time::SystemTime;
use time::PrimitiveDateTime;
use type_safe_data::mail::EmailAddress;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadOnly};

/// Unguarded reads of the directory for other modules' services and hooks.
/// Not exposed over RPC and takes no permission proof: never call it on a
/// caller's behalf.
#[derive(Clone)]
pub struct MembershipQueryService {
    db: Db<PgSource, ReadOnly>,
}

impl MembershipQueryService {
    /// Reads `db`. Give it the primary when the caller reacts to an event
    /// that a write just published: a replica may not have the row yet.
    pub const fn new(db: Db<PgSource, ReadOnly>) -> Self {
        Self { db }
    }
}

/// Where a recipient is in its lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecipientState {
    Member(MemberState),
    ServiceAccount(ServiceAccountState),
}

/// A subject, as a notice addresses it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipient {
    pub state: RecipientState,
    /// `None` only for an invited member that hasn't picked one yet.
    pub display_name: Option<String>,
    /// BCP 47; `None` uses the site default. Always `None` for a service
    /// account.
    pub locale: Option<String>,
    /// Where to send notices, oldest first: the member's notification
    /// address if it chose one, otherwise every verified address. Empty for
    /// a service account or a member without a verified address.
    pub addresses: Vec<EmailAddress>,
}

/// The addresses to notify among a member's, oldest first: its
/// notification address if it chose one, otherwise every verified one.
fn notification_addresses(mut addresses: Vec<ContactAddressEntity>) -> Vec<EmailAddress> {
    if let Some(chosen) = addresses.iter().position(|row| row.is_notification) {
        return vec![addresses.swap_remove(chosen).address];
    }
    addresses
        .into_iter()
        .filter(|row| row.verified)
        .map(|row| row.address)
        .collect()
}

/// The recipient `subject` names, in any state; `None` if it doesn't exist
/// (e.g. it was purged).
#[derive(Debug, Clone, Copy)]
pub struct FindRecipient {
    pub subject: Subject,
}

impl Processor<FindRecipient> for MembershipQueryService {
    type Output = Option<Recipient>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: FindRecipient) -> Result<Option<Recipient>, Error> {
        match input.subject {
            Subject::Member(id) => {
                let id = MemberId(id);
                let Some(member) = self.db.process(FindMember { id }).await? else {
                    return Ok(None);
                };
                let addresses = self
                    .db
                    .process(ListContactAddresses { members: vec![id] })
                    .await?;
                Ok(Some(Recipient {
                    state: RecipientState::Member(member.state),
                    display_name: member.display_name,
                    locale: member.locale,
                    addresses: notification_addresses(addresses),
                }))
            }
            Subject::ServiceAccount(id) => {
                let account = self
                    .db
                    .process(FindServiceAccount {
                        id: ServiceAccountId(id),
                    })
                    .await?;
                Ok(account.map(|account| Recipient {
                    state: RecipientState::ServiceAccount(account.state),
                    display_name: Some(account.display_name),
                    locale: None,
                    addresses: Vec::new(),
                }))
            }
        }
    }
}

/// The active member a visitor names when signing in: by username, or by a
/// verified contact address, both compared without case. `None` for any
/// other identifier, including one of a member that isn't active.
///
/// It reads the same whatever the identifier names, so an unknown one
/// takes as long as a known one.
#[derive(Debug)]
pub struct FindSignInMember {
    pub identifier: String,
}

impl Processor<FindSignInMember> for MembershipQueryService {
    type Output = Option<MemberId>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: FindSignInMember) -> Result<Option<MemberId>, Error> {
        Ok(self
            .db
            .process(FindActiveMemberByIdentifier {
                identifier: input.identifier,
            })
            .await?)
    }
}

/// The address `id` of `member`, verified or not; `None` if the member
/// has no such address.
#[derive(Debug, Clone, Copy)]
pub struct FindContactAddress {
    pub member: MemberId,
    pub id: ContactAddressId,
}

impl Processor<FindContactAddress> for MembershipQueryService {
    type Output = Option<ContactAddressView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(
        &self,
        input: FindContactAddress,
    ) -> Result<Option<ContactAddressView>, Error> {
        let addresses = self
            .db
            .process(ListContactAddresses {
                members: vec![input.member],
            })
            .await?;
        Ok(addresses
            .into_iter()
            .find(|row| row.id == input.id)
            .map(Into::into))
    }
}

/// The names a member goes by. `None` until an invited member picks them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberNames {
    pub username: Option<String>,
    pub display_name: Option<String>,
}

/// The names of `member`, in any state; `None` if it doesn't exist.
#[derive(Debug, Clone, Copy)]
pub struct FindMemberNames {
    pub member: MemberId,
}

impl Processor<FindMemberNames> for MembershipQueryService {
    type Output = Option<MemberNames>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: FindMemberNames) -> Result<Option<MemberNames>, Error> {
        let member = self.db.process(FindMember { id: input.member }).await?;
        Ok(member.map(|member| MemberNames {
            username: member.username,
            display_name: member.display_name,
        }))
    }
}

/// A member's contact address, as claims release it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimAddress {
    pub address: EmailAddress,
    pub verified: bool,
}

/// What the directory says about a member, for the claims of an
/// application it signs in to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimSubject {
    pub username: Option<String>,
    pub display_name: Option<String>,
    pub locale: Option<String>,
    /// UTC.
    pub updated_at: PrimitiveDateTime,
    /// The primary contact address, if the member has one.
    pub primary_address: Option<ClaimAddress>,
    /// Effective groups at `now` (open memberships and every group above
    /// them), by ID with slug, sorted by slug.
    pub groups: Vec<GroupSlug>,
    /// Names of every role held at `now` (organization and group roles),
    /// sorted.
    pub roles: Vec<String>,
}

/// The claim facts of `member` at `now`; `None` unless it exists and is
/// active.
#[derive(Debug, Clone, Copy)]
pub struct FindClaimSubject {
    pub member: MemberId,
    pub now: SystemTime,
}

impl Processor<FindClaimSubject> for MembershipQueryService {
    type Output = Option<ClaimSubject>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: FindClaimSubject) -> Result<Option<ClaimSubject>, Error> {
        let id = input.member;
        let Some(member) = self.db.process(FindMember { id }).await? else {
            return Ok(None);
        };
        if member.state != MemberState::Active {
            return Ok(None);
        }
        let primary_address = self
            .db
            .process(ListContactAddresses { members: vec![id] })
            .await?
            .into_iter()
            .find(|address| address.is_primary)
            .map(|address| ClaimAddress {
                address: address.address,
                verified: address.verified,
            });
        let now = utc(input.now).ok_or_else(|| Error::Io(anyhow!("time out of range")))?;
        let subject = subject_id(Subject::Member(id.0));
        let group_ids: Vec<GroupId> = self
            .db
            .process(EffectiveGroups { subject, now })
            .await?
            .into_iter()
            .map(|group| group.group_id)
            .collect();
        let groups = if group_ids.is_empty() {
            Vec::new()
        } else {
            self.db.process(GroupSlugs { groups: group_ids }).await?
        };
        let role_ids = self.db.process(SubjectRoles { subject, now }).await?;
        let roles = if role_ids.is_empty() {
            Vec::new()
        } else {
            self.db.process(RoleNames { roles: role_ids }).await?
        };
        Ok(Some(ClaimSubject {
            username: member.username,
            display_name: member.display_name,
            locale: member.locale,
            updated_at: member.updated_at,
            primary_address,
            groups,
            roles,
        }))
    }
}

/// Whether `subject` holds any of `roles` at `now`: an organization role
/// granted to it or to a group it counts as a member of, or a group role
/// in a group it is a direct member of. Grants and memberships outside
/// their validity window don't count.
#[derive(Debug)]
pub struct HoldsAnyRole {
    pub subject: Subject,
    pub roles: Vec<RoleId>,
    pub now: SystemTime,
}

impl Processor<HoldsAnyRole> for MembershipQueryService {
    type Output = bool;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: HoldsAnyRole) -> Result<bool, Error> {
        if input.roles.is_empty() {
            return Ok(false);
        }
        let now = utc(input.now).ok_or_else(|| Error::Io(anyhow!("time out of range")))?;
        Ok(self
            .db
            .process(SubjectHoldsAnyRole {
                subject: subject_id(input.subject),
                roles: input.roles,
                now,
            })
            .await?)
    }
}

/// Whether every one of `roles` exists.
#[derive(Debug)]
pub struct RolesExist {
    pub roles: Vec<RoleId>,
}

impl Processor<RolesExist> for MembershipQueryService {
    type Output = bool;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: RolesExist) -> Result<bool, Error> {
        let mut wanted = input.roles;
        wanted.sort_unstable_by_key(|id| id.0);
        wanted.dedup();
        if wanted.is_empty() {
            return Ok(true);
        }
        let count = wanted.len();
        let found = self.db.process(ExistingRoles { roles: wanted }).await?;
        Ok(found.len() == count)
    }
}

/// The active members who may approve a request to join `group` at `now`:
/// root holders, and holders of `membership.groups.write` or of
/// `membership.group.members.write` on the group or a group above it, each
/// once, by ID. A maintainer among them may still be refused when it lacks
/// an organization permission the group passes down. Service accounts are
/// left out: a notice can't reach them.
#[derive(Debug)]
pub struct FindJoinRequestApprovers {
    pub group: GroupId,
    pub now: SystemTime,
}

impl Processor<FindJoinRequestApprovers> for MembershipQueryService {
    type Output = Vec<MemberId>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: FindJoinRequestApprovers) -> Result<Vec<MemberId>, Error> {
        let now = utc(input.now).ok_or_else(|| Error::Io(anyhow!("time out of range")))?;
        Ok(self
            .db
            .process(JoinRequestApprovers {
                group: input.group,
                now,
                groups_write: PermissionSpec::of::<WriteGroups>().name,
                members_write: PermissionSpec::of::<WriteGroupMembers>().name,
            })
            .await?)
    }
}

/// The active members who hold the organization permission `permission` at
/// `now`: root holders, and holders of a role with it, granted to them or to
/// a group they count as a member of; each once, by ID. Service accounts are
/// left out: a notice can't reach them.
#[derive(Debug)]
pub struct FindOrganizationPermissionHolders {
    pub permission: &'static str,
    pub now: SystemTime,
}

impl Processor<FindOrganizationPermissionHolders> for MembershipQueryService {
    type Output = Vec<MemberId>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(
        &self,
        input: FindOrganizationPermissionHolders,
    ) -> Result<Vec<MemberId>, Error> {
        let now = utc(input.now).ok_or_else(|| Error::Io(anyhow!("time out of range")))?;
        Ok(self
            .db
            .process(OrganizationPermissionHolders {
                now,
                permission: input.permission,
            })
            .await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::db::contact_address::ContactAddressId;
    use time::PrimitiveDateTime;
    use uuid::Uuid;

    fn row(address: &str, verified: bool, is_notification: bool) -> ContactAddressEntity {
        let epoch = time::OffsetDateTime::UNIX_EPOCH;
        ContactAddressEntity {
            id: ContactAddressId(Uuid::nil()),
            member_id: MemberId(Uuid::nil()),
            address: EmailAddress::new(address).unwrap(),
            verified,
            is_primary: false,
            created_at: PrimitiveDateTime::new(epoch.date(), epoch.time()),
            is_notification,
        }
    }

    fn addresses(rows: Vec<ContactAddressEntity>) -> Vec<String> {
        notification_addresses(rows)
            .iter()
            .map(|address| address.as_str().to_owned())
            .collect()
    }

    #[test]
    fn the_chosen_address_alone_is_notified() {
        let rows = vec![
            row("a@example.com", true, false),
            row("b@example.com", true, true),
            row("c@example.com", true, false),
        ];
        assert_eq!(addresses(rows), ["b@example.com"]);
    }

    #[test]
    fn without_a_choice_every_verified_address_is_notified() {
        let rows = vec![
            row("a@example.com", true, false),
            row("b@example.com", false, false),
            row("c@example.com", true, false),
        ];
        assert_eq!(addresses(rows), ["a@example.com", "c@example.com"]);
    }

    #[test]
    fn unverified_addresses_are_never_notified() {
        assert!(addresses(vec![row("a@example.com", false, false)]).is_empty());
    }
}
