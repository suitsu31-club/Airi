//! [`PermissionResolver`]: the `rebac::Resolver` of the whole application.
//!
//! A check loads the caller's effective permissions ([`SubjectAuthz`]),
//! from [`SUBJECT_AUTHZ`] or the database, and decides with [`decide`]. The
//! cache entry is dropped by the transaction hook after every write that can
//! change it, and is ignored once a validity window it depends on opens or
//! closes (`stale_at_unix_ms`).
//!
//! It also loads what access checks read, through caches kept the same way:
//! a resource's rule ([`ACCESS_RULES`]) and what a subject's access depends
//! on ([`SUBJECT_ACCESS`]).

use crate::entities::db::access_rule::{
    AccessRuleGroups, AccessRuleRoles, FindAccessRule, ResourceKey,
};
use crate::entities::db::grant::{
    SubjectAuthzNextBoundary, SubjectGroupPermissions, SubjectOrganizationPermissions, SubjectRoles,
};
use crate::entities::db::group::{GroupAncestors as FindGroupAncestors, GroupId};
use crate::entities::db::group_membership::EffectiveGroups;
use crate::entities::db::role::RoleKind;
use crate::entities::db::subject::{SubjectIsActive, subject_id};
use crate::entities::redis::access::{
    ACCESS_RULES, CachedAccessRule, SUBJECT_ACCESS, SubjectAccess,
};
use crate::entities::redis::authz::{
    GROUP_ANCESTORS, GroupAncestors, GroupPermissions, SUBJECT_AUTHZ, SubjectAuthz,
};
use crate::utils::time::{unix_ms, utc};
use base::Error;
use base::entities::redis::RedisDb;
use kanau::processor::Processor;
use rebac::{Access, Caller, PermissionSpec, Scope, Subject, Target};
use std::collections::BTreeMap;
use std::time::SystemTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadOnly, ReadWrite};
use wakuwaku::proof::{DeniedReason, ValidateContext, ValidateError};

/// The caller is not an active subject (unknown, invited, suspended or
/// deleted).
pub static SUBJECT_INACTIVE: DeniedReason = DeniedReason("the caller is not active");
/// A write on a subject who holds root or secret needs root.
pub static TARGET_PRIVILEGED: DeniedReason =
    DeniedReason("only root may change a subject who holds root or secret");
/// The caller doesn't hold the permission there.
pub static MISSING_PERMISSION: DeniedReason = DeniedReason("the caller lacks the permission");
/// A group permission was checked on something that isn't in a group.
pub static SCOPE_MISMATCH: DeniedReason =
    DeniedReason("a group permission is checked on a group target");
/// The target group doesn't exist.
pub static UNKNOWN_GROUP: DeniedReason = DeniedReason("the group does not exist");

/// Decides permission checks from the membership tables, through the Redis
/// caches.
#[derive(Clone)]
pub struct PermissionResolver {
    /// The **primary**, not a replica: a reload right after the hook dropped
    /// an entry must not cache stale grants again.
    db: Db<PgSource, ReadOnly>,
    redis: RedisDb<ReadWrite>,
}

impl PermissionResolver {
    /// `db` must be built on the primary pool.
    pub const fn new(db: Db<PgSource, ReadOnly>, redis: RedisDb<ReadWrite>) -> Self {
        Self { db, redis }
    }

    /// What `subject` may do at `now`: the cached value while it is fresh,
    /// else loaded from the database and cached. An unknown subject is
    /// inactive.
    #[tracing::instrument(skip_all, err)]
    pub async fn authz(&self, subject: Subject, now: SystemTime) -> Result<SubjectAuthz, Error> {
        let id = subject_id(subject);
        let now_utc = utc(now).ok_or_else(|| Error::Io(anyhow::anyhow!("time out of range")))?;
        let now_ms = unix_ms(now_utc);
        if let Some(cached) = self.redis.process(SUBJECT_AUTHZ.get(&id)).await?
            && cached
                .stale_at_unix_ms
                .is_none_or(|stale_at| stale_at > now_ms)
        {
            return Ok(cached);
        }
        let active = self.db.process(SubjectIsActive { subject }).await?;
        let organization = self
            .db
            .process(SubjectOrganizationPermissions {
                subject: id,
                now: now_utc,
            })
            .await?;
        let group = self
            .db
            .process(SubjectGroupPermissions {
                subject: id,
                now: now_utc,
            })
            .await?;
        let stale_at = self
            .db
            .process(SubjectAuthzNextBoundary {
                subject: id,
                now: now_utc,
            })
            .await?;

        let mut authz = SubjectAuthz {
            active,
            stale_at_unix_ms: stale_at.map(unix_ms),
            ..SubjectAuthz::default()
        };
        for row in organization {
            match row.role_kind {
                RoleKind::Root => authz.root = true,
                RoleKind::Secret => authz.secret = true,
                RoleKind::IdentityAdmin | RoleKind::GroupMaintainer | RoleKind::Custom => {}
            }
            if let Some(name) = row.permission_name {
                authz.organization.push(name.0);
            }
        }
        authz.organization.sort_unstable();
        authz.organization.dedup();
        let mut anchors: BTreeMap<Uuid, Vec<String>> = BTreeMap::new();
        for row in group {
            anchors
                .entry(row.group_id.0)
                .or_default()
                .push(row.permission_name.0);
        }
        authz.group = anchors
            .into_iter()
            .map(|(anchor, mut permissions)| {
                permissions.sort_unstable();
                permissions.dedup();
                GroupPermissions {
                    anchor,
                    permissions,
                }
            })
            .collect();

        self.redis
            .process(SUBJECT_AUTHZ.put(&id, authz.clone()))
            .await?;
        Ok(authz)
    }

    /// `group` itself, then each parent up to its top-level group; `None`
    /// when the group doesn't exist.
    #[tracing::instrument(skip_all, err)]
    pub async fn ancestors(&self, group: GroupId) -> Result<Option<Vec<Uuid>>, Error> {
        if let Some(GroupAncestors(ancestors)) =
            self.redis.process(GROUP_ANCESTORS.get(&group)).await?
        {
            return Ok(Some(ancestors));
        }
        let ancestors: Vec<Uuid> = self
            .db
            .process(FindGroupAncestors { group })
            .await?
            .into_iter()
            .map(|id| id.0)
            .collect();
        if ancestors.is_empty() {
            return Ok(None);
        }
        self.redis
            .process(GROUP_ANCESTORS.put(&group, GroupAncestors(ancestors.clone())))
            .await?;
        Ok(Some(ancestors))
    }

    /// The rule of `resource`: the cached value, else loaded from the
    /// database and cached. `None` when it has none.
    #[tracing::instrument(skip_all, err)]
    pub async fn access_rule(
        &self,
        resource: &ResourceKey,
    ) -> Result<Option<CachedAccessRule>, Error> {
        if let Some(cached) = self.redis.process(ACCESS_RULES.get(resource)).await? {
            return Ok(Some(cached));
        }
        let Some(rule) = self
            .db
            .process(FindAccessRule {
                resource: resource.clone(),
            })
            .await?
        else {
            return Ok(None);
        };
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
        let cached = CachedAccessRule {
            owner: rule.owner_id.map(|owner| owner.0),
            everyone: rule.everyone,
            groups: groups.into_iter().map(|group| group.0).collect(),
            roles: roles.into_iter().map(|role| role.0).collect(),
        };
        self.redis
            .process(ACCESS_RULES.put(resource, cached.clone()))
            .await?;
        Ok(Some(cached))
    }

    /// What `subject`'s access depends on at `now`: the cached value while
    /// it is fresh, else loaded from the database and cached. An unknown
    /// subject is inactive.
    #[tracing::instrument(skip_all, err)]
    pub async fn access(&self, subject: Subject, now: SystemTime) -> Result<SubjectAccess, Error> {
        let id = subject_id(subject);
        let now_utc = utc(now).ok_or_else(|| Error::Io(anyhow::anyhow!("time out of range")))?;
        let now_ms = unix_ms(now_utc);
        if let Some(cached) = self.redis.process(SUBJECT_ACCESS.get(&id)).await?
            && cached
                .stale_at_unix_ms
                .is_none_or(|stale_at| stale_at > now_ms)
        {
            return Ok(cached);
        }
        let active = self.db.process(SubjectIsActive { subject }).await?;
        let mut groups: Vec<Uuid> = self
            .db
            .process(EffectiveGroups {
                subject: id,
                now: now_utc,
            })
            .await?
            .into_iter()
            .map(|group| group.group_id.0)
            .collect();
        groups.sort_unstable();
        let roles = self
            .db
            .process(SubjectRoles {
                subject: id,
                now: now_utc,
            })
            .await?
            .into_iter()
            .map(|role| role.0)
            .collect();
        let stale_at = self
            .db
            .process(SubjectAuthzNextBoundary {
                subject: id,
                now: now_utc,
            })
            .await?;
        let access = SubjectAccess {
            active,
            groups,
            roles,
            stale_at_unix_ms: stale_at.map(unix_ms),
        };
        self.redis
            .process(SUBJECT_ACCESS.put(&id, access.clone()))
            .await?;
        Ok(access)
    }
}

impl ValidateContext for PermissionResolver {
    type IoError = Error;
}

/// The subject a target names, if any.
const fn target_subject(target: Target) -> Option<Subject> {
    match target {
        Target::Subject(subject) | Target::GroupSubject { subject, .. } => Some(subject),
        Target::Organization | Target::Group(_) => None,
    }
}

/// The group a target is in, if any.
const fn target_group(target: Target) -> Option<Uuid> {
    match target {
        Target::Group(group) | Target::GroupSubject { group, .. } => Some(group),
        Target::Organization | Target::Subject(_) => None,
    }
}

/// Whether the check needs the target subject's permissions: a write on a
/// subject other than the caller.
fn privileged_target(
    caller: Subject,
    permission: &PermissionSpec,
    target: Target,
) -> Option<Subject> {
    target_subject(target)
        .filter(|subject| *subject != caller && permission.access == Access::Write)
}

/// Whether `caller` (as `caller_subject`) may `permission` on `target`.
///
/// `target_authz` is the target subject's authz, needed when
/// [`privileged_target`] names one; `ancestors` is the target group's
/// ancestors (`None` if it doesn't exist), needed for a group permission.
pub(crate) fn decide(
    caller: &SubjectAuthz,
    caller_subject: Subject,
    target_authz: Option<&SubjectAuthz>,
    ancestors: Option<&[Uuid]>,
    permission: &PermissionSpec,
    target: Target,
) -> Result<(), DeniedReason> {
    if !caller.active {
        return Err(SUBJECT_INACTIVE);
    }
    if caller.root {
        return Ok(());
    }
    if privileged_target(caller_subject, permission, target).is_some()
        && target_authz.is_some_and(|target| target.root || target.secret)
    {
        return Err(TARGET_PRIVILEGED);
    }
    if caller.secret && permission.access == Access::Read {
        return Ok(());
    }
    match permission.scope {
        Scope::Organization => {
            if caller
                .organization
                .iter()
                .any(|name| name == permission.name)
            {
                Ok(())
            } else {
                Err(MISSING_PERMISSION)
            }
        }
        Scope::Group => {
            if target_group(target).is_none() {
                return Err(SCOPE_MISMATCH);
            }
            let ancestors = ancestors.ok_or(UNKNOWN_GROUP)?;
            let holds = caller.group.iter().any(|entry| {
                ancestors.contains(&entry.anchor)
                    && entry.permissions.iter().any(|name| name == permission.name)
            });
            if holds {
                Ok(())
            } else {
                Err(MISSING_PERMISSION)
            }
        }
    }
}

impl rebac::Resolver for PermissionResolver {
    async fn resolve(
        &self,
        caller: &Caller,
        permission: &PermissionSpec,
        target: Target,
    ) -> Result<(), ValidateError<Error>> {
        let now = SystemTime::now();
        let caller_subject = caller.subject();
        let caller_authz = self
            .authz(caller_subject, now)
            .await
            .map_err(ValidateError::IoError)?;
        let target_authz = match privileged_target(caller_subject, permission, target) {
            Some(subject) if caller_authz.active && !caller_authz.root => Some(
                self.authz(subject, now)
                    .await
                    .map_err(ValidateError::IoError)?,
            ),
            _ => None,
        };
        let ancestors = match (permission.scope, target_group(target)) {
            (Scope::Group, Some(group)) => self
                .ancestors(GroupId(group))
                .await
                .map_err(ValidateError::IoError)?,
            _ => None,
        };
        decide(
            &caller_authz,
            caller_subject,
            target_authz.as_ref(),
            ancestors.as_deref(),
            permission,
            target,
        )
        .map_err(ValidateError::Deny)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rebac::BuiltinRole;

    const READ_MEMBERS: PermissionSpec =
        spec("membership.members.read", Scope::Organization, Access::Read);
    const WRITE_MEMBERS: PermissionSpec = spec(
        "membership.members.write",
        Scope::Organization,
        Access::Write,
    );
    const WRITE_GROUP: PermissionSpec = spec("membership.group.write", Scope::Group, Access::Write);

    const fn spec(name: &'static str, scope: Scope, access: Access) -> PermissionSpec {
        PermissionSpec {
            name,
            scope,
            access,
            description: "",
            default_roles: &[] as &[BuiltinRole],
        }
    }

    fn uuid(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn active() -> SubjectAuthz {
        SubjectAuthz {
            active: true,
            ..SubjectAuthz::default()
        }
    }

    fn root() -> SubjectAuthz {
        SubjectAuthz {
            root: true,
            ..active()
        }
    }

    fn secret() -> SubjectAuthz {
        SubjectAuthz {
            secret: true,
            ..active()
        }
    }

    fn identity_admin() -> SubjectAuthz {
        SubjectAuthz {
            organization: vec![READ_MEMBERS.name.into(), WRITE_MEMBERS.name.into()],
            ..active()
        }
    }

    const CALLER: Subject = Subject::Member(Uuid::from_u128(1));
    const OTHER: Subject = Subject::Member(Uuid::from_u128(2));

    #[test]
    fn inactive_caller_is_denied() {
        let caller = SubjectAuthz {
            active: false,
            ..root()
        };
        assert_eq!(
            decide(
                &caller,
                CALLER,
                None,
                None,
                &READ_MEMBERS,
                Target::Organization
            ),
            Err(SUBJECT_INACTIVE)
        );
    }

    #[test]
    fn root_is_allowed_even_on_a_privileged_target() {
        assert_eq!(
            decide(
                &root(),
                CALLER,
                Some(&root()),
                None,
                &WRITE_MEMBERS,
                Target::Subject(OTHER)
            ),
            Ok(())
        );
        assert_eq!(
            decide(
                &root(),
                CALLER,
                None,
                None,
                &WRITE_GROUP,
                Target::Group(uuid(9))
            ),
            Ok(())
        );
    }

    #[test]
    fn secret_reads_but_does_not_write() {
        assert_eq!(
            decide(
                &secret(),
                CALLER,
                None,
                None,
                &READ_MEMBERS,
                Target::Organization
            ),
            Ok(())
        );
        assert_eq!(
            decide(
                &secret(),
                CALLER,
                None,
                None,
                &WRITE_MEMBERS,
                Target::Organization
            ),
            Err(MISSING_PERMISSION)
        );
    }

    #[test]
    fn writing_a_privileged_target_needs_root() {
        for target in [root(), secret()] {
            assert_eq!(
                decide(
                    &identity_admin(),
                    CALLER,
                    Some(&target),
                    None,
                    &WRITE_MEMBERS,
                    Target::Subject(OTHER)
                ),
                Err(TARGET_PRIVILEGED)
            );
        }
        // Reading one, or writing an unprivileged one, is the usual check.
        assert_eq!(
            decide(
                &identity_admin(),
                CALLER,
                None,
                None,
                &READ_MEMBERS,
                Target::Subject(OTHER)
            ),
            Ok(())
        );
        assert_eq!(
            decide(
                &identity_admin(),
                CALLER,
                Some(&active()),
                None,
                &WRITE_MEMBERS,
                Target::Subject(OTHER)
            ),
            Ok(())
        );
    }

    #[test]
    fn privileged_target_is_only_another_subject_on_write() {
        assert_eq!(
            privileged_target(CALLER, &WRITE_MEMBERS, Target::Subject(CALLER)),
            None
        );
        assert_eq!(
            privileged_target(CALLER, &READ_MEMBERS, Target::Subject(OTHER)),
            None
        );
        assert_eq!(
            privileged_target(
                CALLER,
                &WRITE_GROUP,
                Target::GroupSubject {
                    group: uuid(9),
                    subject: OTHER
                }
            ),
            Some(OTHER)
        );
    }

    #[test]
    fn group_permission_reaches_down_from_its_anchor_only() {
        let (parent, child, sibling) = (uuid(10), uuid(11), uuid(12));
        let maintainer = SubjectAuthz {
            group: vec![GroupPermissions {
                anchor: parent,
                permissions: vec![WRITE_GROUP.name.into()],
            }],
            ..active()
        };
        assert_eq!(
            decide(
                &maintainer,
                CALLER,
                None,
                Some(&[child, parent]),
                &WRITE_GROUP,
                Target::Group(child)
            ),
            Ok(())
        );
        assert_eq!(
            decide(
                &maintainer,
                CALLER,
                None,
                Some(&[sibling]),
                &WRITE_GROUP,
                Target::Group(sibling)
            ),
            Err(MISSING_PERMISSION)
        );
        assert_eq!(
            decide(
                &maintainer,
                CALLER,
                None,
                None,
                &WRITE_GROUP,
                Target::Group(uuid(99))
            ),
            Err(UNKNOWN_GROUP)
        );
    }

    #[test]
    fn group_permission_on_an_organization_target_is_a_scope_mismatch() {
        assert_eq!(
            decide(
                &active(),
                CALLER,
                None,
                None,
                &WRITE_GROUP,
                Target::Organization
            ),
            Err(SCOPE_MISMATCH)
        );
        assert_eq!(
            decide(
                &active(),
                CALLER,
                None,
                None,
                &WRITE_GROUP,
                Target::Subject(OTHER)
            ),
            Err(SCOPE_MISMATCH)
        );
    }
}
