//! Access rules: who may use a resource another module owns, such as an
//! application of `connection`, so every protocol gets the same answer.
//!
//! - [`AccessRuleService`] reads and changes a rule for a caller who owns
//!   the resource or holds `membership.access_rules.read` / `.write`.
//! - [`ResourceAccessService`] is **internal only**: the module that owns a
//!   resource creates its rule with it ([`CreateAccessRule`]), deletes it
//!   with it ([`DeleteAccessRule`]), and asks [`CheckAccess`] whether a
//!   member may use it, or [`CheckServiceAccountAccess`] whether a service
//!   account may. It takes no permission proof and is never exposed over
//!   RPC.
//!
//! A new rule admits nobody but the resource's owner; groups, roles or
//! every active member are added with [`SetAccessRule`]. [`decide_access`]
//! states the decision. Root gets no exception: like anyone else, it is
//! admitted by being named.
//!
//! Every write runs as a transaction flow that reports its resource, so the
//! cached rule is dropped after it commits.

use crate::entities::db::access_rule::{
    AccessRuleEntity, AccessRuleGroupEntity, AccessRuleGroups, AccessRuleRoleEntity,
    AccessRuleRoles, DeleteAccessRule as DeleteAccessRuleRow, DeleteAccessRuleGroups,
    DeleteAccessRuleRoles, FindAccessRule, InsertAccessRule, InsertAccessRuleGroups,
    InsertAccessRuleRoles, ResourceKey, SetAccessRuleEveryone,
};
use crate::entities::db::group::{GroupEntity, GroupId};
use crate::entities::db::member::MemberId;
use crate::entities::db::role::{RoleEntity, RoleId};
use crate::entities::db::service_account::ServiceAccountId;
use crate::entities::db::subject::{SubjectEntity, subject_of};
use crate::entities::redis::access::{CachedAccessRule, SubjectAccess};
use crate::permissions::{ReadAccessRules, WriteAccessRules};
use crate::services::access::{Guard, OwnerOr, ResourceObject};
use crate::services::authz_cache::{AuthzReport, MembershipDb, committed, rollback};
use crate::services::resolver::PermissionResolver;
use crate::utils::time::utc;
use anyhow::anyhow;
use base::Error;
use kanau::processor::Processor;
use rebac::Subject;
use sqlx::Postgres;
use std::time::SystemTime;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::transaction::{Either, Transaction, Tx, TxEnd, TxFlow, TxState};
use wakuwaku::entity::tx_effect;

/// The caller may read the resource's rule.
pub type ReadAccessRuleGuard = Guard<ResourceObject, OwnerOr<ReadAccessRules, ResourceObject>>;
/// The caller may change the resource's rule.
pub type WriteAccessRuleGuard = Guard<ResourceObject, OwnerOr<WriteAccessRules, ResourceObject>>;

/// A resource's access rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessRuleView {
    pub resource: ResourceKey,
    /// `None` for a resource created without an owner, and once the owner
    /// is purged.
    pub owner: Option<Subject>,
    /// Every active member is admitted.
    pub everyone: bool,
    /// Groups whose members, and the members of every group under them, are
    /// admitted; sorted.
    pub groups: Vec<GroupId>,
    /// Roles whose holders are admitted; sorted.
    pub roles: Vec<RoleId>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC.
    pub updated_at: PrimitiveDateTime,
}

impl AccessRuleView {
    fn new(rule: AccessRuleEntity, groups: Vec<GroupId>, roles: Vec<RoleId>) -> Self {
        Self {
            resource: ResourceKey {
                kind: rule.resource_kind,
                id: rule.resource_id,
            },
            owner: rule
                .owner_id
                .zip(rule.owner_kind)
                .map(|(id, kind)| subject_of(id, kind)),
            everyone: rule.everyone,
            groups,
            roles,
            created_at: rule.created_at,
            updated_at: rule.updated_at,
        }
    }
}

/// Why [`CheckAccess`] admitted a member. When several reasons hold, the
/// first in this order is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AllowReason {
    /// The member owns the resource.
    Owner,
    /// The rule admits every active member.
    Everyone,
    /// The member counts as a member of this group the rule names.
    Group(GroupId),
    /// The member holds this role the rule names.
    Role(RoleId),
}

/// Why [`CheckAccess`] refused a member.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DenyReason {
    /// The resource has no rule.
    UnknownResource,
    /// The member doesn't exist or isn't active.
    Inactive,
    /// Nothing in the rule names the member.
    NotAdmitted,
}

/// What [`CheckAccess`] decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessDecision {
    Allow(AllowReason),
    Deny(DenyReason),
}

/// Whether `rule` admits the member `member`, whose access depends on
/// `access`: never while it is inactive; otherwise as its owner, as an
/// active member when the rule admits everyone, as a member of a group the
/// rule names (directly or through a group under it), or as a holder of a
/// role the rule names.
pub fn decide_access(
    member: Uuid,
    access: &SubjectAccess,
    rule: &CachedAccessRule,
) -> AccessDecision {
    if !access.active {
        return AccessDecision::Deny(DenyReason::Inactive);
    }
    if rule.owner == Some(member) {
        return AccessDecision::Allow(AllowReason::Owner);
    }
    if rule.everyone {
        return AccessDecision::Allow(AllowReason::Everyone);
    }
    admitted_by_group_or_role(access, rule)
}

/// Whether `rule` admits the service account whose access depends on
/// `access`: never while it is inactive; otherwise as a member of a group
/// the rule names, or a holder of a role it names. `everyone` (every
/// active *member*) and the owner never admit a service account.
pub fn decide_service_account_access(
    access: &SubjectAccess,
    rule: &CachedAccessRule,
) -> AccessDecision {
    if !access.active {
        return AccessDecision::Deny(DenyReason::Inactive);
    }
    admitted_by_group_or_role(access, rule)
}

/// Whether the active subject whose access depends on `access` counts as a
/// member of a group `rule` names, or holds a role it names.
fn admitted_by_group_or_role(access: &SubjectAccess, rule: &CachedAccessRule) -> AccessDecision {
    if let Some(group) = rule
        .groups
        .iter()
        .find(|group| access.groups.contains(group))
    {
        return AccessDecision::Allow(AllowReason::Group(GroupId(*group)));
    }
    if let Some(role) = rule.roles.iter().find(|role| access.roles.contains(role)) {
        return AccessDecision::Allow(AllowReason::Role(RoleId(*role)));
    }
    AccessDecision::Deny(DenyReason::NotAdmitted)
}

/// The guard's resource's rule; `NotFound` if it has none.
pub struct GetAccessRule {
    pub guard: ReadAccessRuleGuard,
}

/// Replace whom the guard's resource's rule admits besides its owner.
/// Duplicates are ignored. `NotFound` if the resource has no rule; an
/// unknown group or role is `InvalidInput`.
pub struct SetAccessRule {
    pub guard: WriteAccessRuleGuard,
    pub everyone: bool,
    pub groups: Vec<GroupId>,
    pub roles: Vec<RoleId>,
}

/// Create the rule of a new resource, admitting only `owner`. A resource
/// that has a rule, a malformed kind or an unknown owner is `InvalidInput`.
pub struct CreateAccessRule {
    pub resource: ResourceKey,
    /// The subject the resource belongs to, usually the caller who created
    /// it; `None` for a resource nobody owns.
    pub owner: Option<Subject>,
}

/// Delete the rule of a resource being deleted. Deleting a rule that
/// doesn't exist does nothing, so the owning module may retry.
pub struct DeleteAccessRule {
    pub resource: ResourceKey,
}

/// Whether `member` may use `resource` now; see [`decide_access`].
pub struct CheckAccess {
    pub member: MemberId,
    pub resource: ResourceKey,
}

/// Whether `service_account` may use `resource` now; see
/// [`decide_service_account_access`].
pub struct CheckServiceAccountAccess {
    pub service_account: ServiceAccountId,
    pub resource: ResourceKey,
}

/// Reads and changes access rules on a caller's behalf.
#[derive(Clone)]
pub struct AccessRuleService {
    db: MembershipDb,
}

impl AccessRuleService {
    pub const fn new(db: MembershipDb) -> Self {
        Self { db }
    }
}

impl Processor<GetAccessRule> for AccessRuleService {
    type Output = AccessRuleView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: GetAccessRule) -> Result<AccessRuleView, Error> {
        let ResourceObject(resource) = &input.guard.subject().object;
        let rule = self
            .db
            .process(FindAccessRule {
                resource: resource.clone(),
            })
            .await?
            .ok_or(Error::NotFound)?;
        let groups = self
            .db
            .process(AccessRuleGroups {
                resource: resource.clone(),
            })
            .await?;
        let roles = self
            .db
            .process(AccessRuleRoles {
                resource: resource.clone(),
            })
            .await?;
        Ok(AccessRuleView::new(rule, groups, roles))
    }
}

impl Processor<SetAccessRule> for AccessRuleService {
    type Output = AccessRuleView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: SetAccessRule) -> Result<AccessRuleView, Error> {
        let ResourceObject(resource) = &input.guard.subject().object;
        let mut groups = input.groups;
        groups.sort_unstable_by_key(|group| group.0);
        groups.dedup();
        let mut roles = input.roles;
        roles.sort_unstable_by_key(|role| role.0);
        roles.dedup();
        let now = utc(SystemTime::now()).ok_or_else(|| Error::Io(anyhow!("time out of range")))?;
        transact(
            &self.db,
            SetOp {
                resource: resource.clone(),
                everyone: input.everyone,
                groups,
                roles,
                now,
            },
        )
        .await
    }
}

/// Access rules for the module that owns each resource. **Internal only:**
/// it takes no permission proof and is never exposed over RPC; the owning
/// module calls it from its own guarded operations.
#[derive(Clone)]
pub struct ResourceAccessService {
    db: MembershipDb,
    resolver: PermissionResolver,
}

impl ResourceAccessService {
    pub const fn new(db: MembershipDb, resolver: PermissionResolver) -> Self {
        Self { db, resolver }
    }
}

impl Processor<CreateAccessRule> for ResourceAccessService {
    type Output = AccessRuleView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: CreateAccessRule) -> Result<AccessRuleView, Error> {
        transact(
            &self.db,
            CreateOp(InsertAccessRule {
                resource: input.resource,
                owner: input.owner,
            }),
        )
        .await
    }
}

impl Processor<DeleteAccessRule> for ResourceAccessService {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: DeleteAccessRule) -> Result<(), Error> {
        transact(&self.db, DeleteOp(input.resource)).await
    }
}

impl Processor<CheckAccess> for ResourceAccessService {
    type Output = AccessDecision;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: CheckAccess) -> Result<AccessDecision, Error> {
        let Some(rule) = self.resolver.access_rule(&input.resource).await? else {
            return Ok(AccessDecision::Deny(DenyReason::UnknownResource));
        };
        let access = self
            .resolver
            .access(Subject::Member(input.member.0), SystemTime::now())
            .await?;
        Ok(decide_access(input.member.0, &access, &rule))
    }
}

impl Processor<CheckServiceAccountAccess> for ResourceAccessService {
    type Output = AccessDecision;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: CheckServiceAccountAccess) -> Result<AccessDecision, Error> {
        let Some(rule) = self.resolver.access_rule(&input.resource).await? else {
            return Ok(AccessDecision::Deny(DenyReason::UnknownResource));
        };
        let access = self
            .resolver
            .access(
                Subject::ServiceAccount(input.service_account.0),
                SystemTime::now(),
            )
            .await?;
        Ok(decide_service_account_access(&access, &rule))
    }
}

/// Run `op` as one transaction, dropping the cached rule after the commit.
async fn transact<O: RuleOp>(db: &MembershipDb, op: O) -> Result<O::Output, Error> {
    committed(db.process(Transaction(RuleFlow::Start(op))).await)
}

/// A broken constraint is bad input: a rule that exists, a malformed kind,
/// an unknown owner, group or role.
fn db_error(error: sqlx::Error) -> Error {
    match &error {
        sqlx::Error::Database(db)
            if db.is_unique_violation()
                || db.is_foreign_key_violation()
                || db.is_check_violation() =>
        {
            Error::InvalidInput
        }
        _ => Error::Database(error),
    }
}

tx_effect! {
    /// Everything a [`RuleFlow`] touches.
    enum RuleEffect {
        write AccessRuleEntity,
        write AccessRuleGroupEntity,
        write AccessRuleRoleEntity,
        read GroupEntity,
        read RoleEntity,
        read SubjectEntity,
    }
}

/// What an operation's transaction gives back: the transaction, and the
/// output, or why it rolls back.
type Ran<'c, O> = (Tx<'c, RuleFlow<O>>, Result<<O as RuleOp>::Output, Error>);

/// One write of this module's access rules, run in a transaction by
/// [`RuleFlow`]. Each changes the rule of one resource.
trait RuleOp: Send + Sized {
    type Output: Send;

    /// The resource whose cached rule the write invalidates.
    fn resource(&self) -> ResourceKey;

    /// Run the queries in order on `tx`; an error rolls back.
    fn run<'c>(self, tx: Tx<'c, RuleFlow<Self>>) -> impl Future<Output = Ran<'c, Self>> + Send;
}

/// The transaction flow of every [`RuleOp`]: run it, then commit reporting
/// its resource, or roll back.
enum RuleFlow<O: RuleOp> {
    Start(O),
    End(TxEnd<RuleFlow<O>>),
}

impl<O: RuleOp> From<TxEnd<Self>> for RuleFlow<O> {
    fn from(end: TxEnd<Self>) -> Self {
        Self::End(end)
    }
}

impl<O: RuleOp> TxFlow for RuleFlow<O> {
    type Capability = RuleEffect;
    type Database = Postgres;
    type Commit = O::Output;
    type Abort = Error;
    type Report = AuthzReport;

    async fn step(tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let op = match state {
            Self::Start(op) => op,
            end @ Self::End(_) => return tx.end(end).await,
        };
        let resource = op.resource();
        let (tx, result) = op.run(tx).await;
        let end = match result {
            Ok(output) => TxEnd::Commit {
                output,
                report: AuthzReport::resource(resource),
            },
            Err(error) => rollback(error),
        };
        tx.end(Self::End(end)).await
    }

    fn finished(self) -> Either<Self, TxEnd<Self>> {
        match self {
            Self::End(end) => Either::Right(end),
            state => Either::Left(state),
        }
    }
}

/// Run `$query` on the transaction `$tx`; on error, return it from the
/// [`RuleOp::run`] as bad input or a database failure ([`db_error`]).
macro_rules! run {
    ($tx:ident, $query:expr) => {{
        let (next, result) = $tx.run($query).await;
        $tx = next;
        match result {
            Ok(value) => value,
            Err(error) => return ($tx, Err(db_error(error))),
        }
    }};
}

struct CreateOp(InsertAccessRule);

impl RuleOp for CreateOp {
    type Output = AccessRuleView;

    fn resource(&self) -> ResourceKey {
        self.0.resource.clone()
    }

    async fn run<'c>(self, mut tx: Tx<'c, RuleFlow<Self>>) -> Ran<'c, Self> {
        let rule = run!(tx, self.0);
        (tx, Ok(AccessRuleView::new(rule, Vec::new(), Vec::new())))
    }
}

struct SetOp {
    resource: ResourceKey,
    everyone: bool,
    /// Sorted, without duplicates.
    groups: Vec<GroupId>,
    /// Sorted, without duplicates.
    roles: Vec<RoleId>,
    now: PrimitiveDateTime,
}

impl RuleOp for SetOp {
    type Output = AccessRuleView;

    fn resource(&self) -> ResourceKey {
        self.resource.clone()
    }

    async fn run<'c>(self, mut tx: Tx<'c, RuleFlow<Self>>) -> Ran<'c, Self> {
        let rule = run!(
            tx,
            SetAccessRuleEveryone {
                resource: self.resource.clone(),
                everyone: self.everyone,
                now: self.now,
            }
        );
        let Some(rule) = rule else {
            return (tx, Err(Error::NotFound));
        };
        run!(
            tx,
            DeleteAccessRuleGroups {
                resource: self.resource.clone(),
            }
        );
        run!(
            tx,
            InsertAccessRuleGroups {
                resource: self.resource.clone(),
                groups: self.groups.clone(),
            }
        );
        run!(
            tx,
            DeleteAccessRuleRoles {
                resource: self.resource.clone(),
            }
        );
        run!(
            tx,
            InsertAccessRuleRoles {
                resource: self.resource,
                roles: self.roles.clone(),
            }
        );
        (tx, Ok(AccessRuleView::new(rule, self.groups, self.roles)))
    }
}

struct DeleteOp(ResourceKey);

impl RuleOp for DeleteOp {
    type Output = ();

    fn resource(&self) -> ResourceKey {
        self.0.clone()
    }

    async fn run<'c>(self, mut tx: Tx<'c, RuleFlow<Self>>) -> Ran<'c, Self> {
        run!(tx, DeleteAccessRuleRow { resource: self.0 });
        (tx, Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEMBER: Uuid = Uuid::from_u128(1);
    const OTHER: Uuid = Uuid::from_u128(2);
    const PARENT: Uuid = Uuid::from_u128(10);
    const TEAM: Uuid = Uuid::from_u128(11);
    const ELSEWHERE: Uuid = Uuid::from_u128(12);
    const STAFF: Uuid = Uuid::from_u128(20);

    /// An active member counting as a member of `groups` and holding
    /// `roles`.
    fn active(groups: &[Uuid], roles: &[Uuid]) -> SubjectAccess {
        SubjectAccess {
            active: true,
            groups: groups.to_vec(),
            roles: roles.to_vec(),
            stale_at_unix_ms: None,
        }
    }

    #[test]
    fn a_new_rule_admits_only_its_owner() {
        let rule = CachedAccessRule {
            owner: Some(MEMBER),
            ..CachedAccessRule::default()
        };
        assert_eq!(
            decide_access(MEMBER, &active(&[], &[]), &rule),
            AccessDecision::Allow(AllowReason::Owner)
        );
        assert_eq!(
            decide_access(OTHER, &active(&[PARENT], &[STAFF]), &rule),
            AccessDecision::Deny(DenyReason::NotAdmitted)
        );
        let unowned = CachedAccessRule::default();
        assert_eq!(
            decide_access(MEMBER, &active(&[PARENT], &[STAFF]), &unowned),
            AccessDecision::Deny(DenyReason::NotAdmitted)
        );
    }

    #[test]
    fn an_inactive_member_is_refused_whatever_the_rule_says() {
        let rule = CachedAccessRule {
            owner: Some(MEMBER),
            everyone: true,
            groups: vec![PARENT],
            roles: vec![STAFF],
        };
        let inactive = SubjectAccess {
            active: false,
            ..active(&[PARENT], &[STAFF])
        };
        assert_eq!(
            decide_access(MEMBER, &inactive, &rule),
            AccessDecision::Deny(DenyReason::Inactive)
        );
    }

    #[test]
    fn a_rule_admits_by_everyone_group_or_role() {
        let everyone = CachedAccessRule {
            everyone: true,
            ..CachedAccessRule::default()
        };
        assert_eq!(
            decide_access(OTHER, &active(&[], &[]), &everyone),
            AccessDecision::Allow(AllowReason::Everyone)
        );

        let named = CachedAccessRule {
            owner: Some(MEMBER),
            everyone: false,
            groups: vec![PARENT],
            roles: vec![STAFF],
        };
        // `TEAM` is under `PARENT`: the member counts as a member of both.
        assert_eq!(
            decide_access(OTHER, &active(&[PARENT, TEAM], &[]), &named),
            AccessDecision::Allow(AllowReason::Group(GroupId(PARENT)))
        );
        assert_eq!(
            decide_access(OTHER, &active(&[ELSEWHERE], &[STAFF]), &named),
            AccessDecision::Allow(AllowReason::Role(RoleId(STAFF)))
        );
        assert_eq!(
            decide_access(OTHER, &active(&[ELSEWHERE], &[]), &named),
            AccessDecision::Deny(DenyReason::NotAdmitted)
        );
    }

    #[test]
    fn a_service_account_is_admitted_only_by_group_or_role() {
        let open = CachedAccessRule {
            owner: Some(MEMBER),
            everyone: true,
            ..CachedAccessRule::default()
        };
        assert_eq!(
            decide_service_account_access(&active(&[], &[]), &open),
            AccessDecision::Deny(DenyReason::NotAdmitted)
        );

        let named = CachedAccessRule {
            owner: None,
            everyone: true,
            groups: vec![PARENT],
            roles: vec![STAFF],
        };
        assert_eq!(
            decide_service_account_access(&active(&[PARENT], &[]), &named),
            AccessDecision::Allow(AllowReason::Group(GroupId(PARENT)))
        );
        assert_eq!(
            decide_service_account_access(&active(&[], &[STAFF]), &named),
            AccessDecision::Allow(AllowReason::Role(RoleId(STAFF)))
        );
        let inactive = SubjectAccess {
            active: false,
            ..active(&[PARENT], &[])
        };
        assert_eq!(
            decide_service_account_access(&inactive, &named),
            AccessDecision::Deny(DenyReason::Inactive)
        );
    }
}
