//! `PermissionSyncService`: writes the permissions declared in code to the
//! database (`manage-tool permissions sync`).
//!
//! The sync makes `membership.permission` equal the declared list: it
//! writes every declared permission, deletes the ones code no longer
//! declares (their role permissions cascade), and gives `identity_admin`
//! and `group_maintainer` exactly their declared defaults. It can change
//! anyone's permissions, so it drops every cached authz.

use crate::entities::db::permission::{
    Access, AllSubjectIds, DeletePermissionsExcept, DeleteRescopedRolePermissions,
    PermissionEntity, Scope, UpsertPermissions,
};
use crate::entities::db::role::{
    DeleteRolePermissions, InsertRolePermissions, RoleId, RoleKind, RolePermissionEntity,
};
use crate::entities::db::subject::SubjectEntity;
use crate::services::authz_cache::{AuthzReport, MembershipDb, committed, rollback};
use base::Error;
use kanau::processor::Processor;
use rebac::{BuiltinRole, PermissionSpec};
use sqlx::Postgres;
use std::collections::HashSet;
use wakuwaku::entity::sqlx::transaction::{Either, Transaction, Tx, TxEnd, TxFlow, TxState};
use wakuwaku::entity::tx_effect;

/// Syncs declared permissions. Unguarded: only `manage-tool` builds it.
#[derive(Clone)]
pub struct PermissionSyncService {
    db: MembershipDb,
}

impl PermissionSyncService {
    pub const fn new(db: MembershipDb) -> Self {
        Self { db }
    }
}

/// Make the stored permissions equal `specs`. `InvalidInput` when a name
/// breaks the format, a name is listed twice, or a default role doesn't
/// match the permission's scope.
#[derive(Debug, Clone)]
pub struct SyncPermissions {
    pub specs: Vec<PermissionSpec>,
}

/// What a sync changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncReport {
    /// Permissions written (all declared ones).
    pub upserted: u64,
    /// Permissions deleted because code no longer declares them.
    pub deleted: u64,
}

impl Processor<SyncPermissions> for PermissionSyncService {
    type Output = SyncReport;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: SyncPermissions) -> Result<SyncReport, Error> {
        let plan = SyncPlan::new(&input.specs)?;
        committed(self.db.process(Transaction(SyncFlow::Start(plan))).await)
    }
}

/// A permission name: dot-separated segments of `a-z`, `0-9` and `_`, each
/// starting with a letter; at most 128 characters.
fn is_permission_name(name: &str) -> bool {
    name.len() <= 128
        && name.split('.').all(|segment| {
            segment
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_lowercase)
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        })
}

/// Whether `role` may hold a permission of `scope`.
const fn fits(role: BuiltinRole, scope: rebac::Scope) -> bool {
    matches!(
        (role, scope),
        (BuiltinRole::IdentityAdmin, rebac::Scope::Organization)
            | (BuiltinRole::GroupMaintainer, rebac::Scope::Group)
    )
}

/// The validated rows of a sync.
#[derive(Debug, Default)]
struct SyncPlan {
    names: Vec<String>,
    scopes: Vec<String>,
    accesses: Vec<String>,
    descriptions: Vec<String>,
    identity_admin: Vec<String>,
    group_maintainer: Vec<String>,
}

impl SyncPlan {
    fn new(specs: &[PermissionSpec]) -> Result<Self, Error> {
        let mut seen = HashSet::with_capacity(specs.len());
        let mut plan = Self::default();
        for spec in specs {
            if !is_permission_name(spec.name) || !seen.insert(spec.name) {
                return Err(Error::InvalidInput);
            }
            for &role in spec.default_roles {
                if !fits(role, spec.scope) {
                    return Err(Error::InvalidInput);
                }
                match role {
                    BuiltinRole::IdentityAdmin => plan.identity_admin.push(spec.name.to_owned()),
                    BuiltinRole::GroupMaintainer => {
                        plan.group_maintainer.push(spec.name.to_owned());
                    }
                }
            }
            plan.names.push(spec.name.to_owned());
            plan.scopes
                .push(Scope::from(spec.scope).as_str().to_owned());
            plan.accesses
                .push(Access::from(spec.access).as_str().to_owned());
            plan.descriptions.push(spec.description.to_owned());
        }
        Ok(plan)
    }
}

enum SyncFlow {
    Start(SyncPlan),
    End(TxEnd<SyncFlow>),
}

tx_effect! {
    enum SyncEffect {
        write PermissionEntity,
        write RolePermissionEntity,
        read SubjectEntity,
    }
}

impl From<TxEnd<Self>> for SyncFlow {
    fn from(end: TxEnd<Self>) -> Self {
        Self::End(end)
    }
}

/// Run `$query` on `$tx`; on error, end the transaction with a rollback.
macro_rules! run {
    ($tx:ident, $query:expr) => {{
        let (next, result) = $tx.run($query).await;
        $tx = next;
        match result {
            Ok(value) => value,
            Err(error) => return $tx.end(SyncFlow::End(rollback(error.into()))).await,
        }
    }};
}

impl TxFlow for SyncFlow {
    type Capability = SyncEffect;
    type Database = Postgres;
    type Commit = SyncReport;
    type Abort = Error;
    type Report = AuthzReport;

    async fn step(tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let plan = match state {
            Self::Start(plan) => plan,
            end @ Self::End(_) => return tx.end(end).await,
        };
        let mut tx = tx;
        run!(
            tx,
            DeleteRescopedRolePermissions {
                names: plan.names.clone(),
                scopes: plan.scopes.clone(),
            }
        );
        let upserted = run!(
            tx,
            UpsertPermissions {
                names: plan.names.clone(),
                scopes: plan.scopes,
                accesses: plan.accesses,
                descriptions: plan.descriptions,
            }
        );
        let deleted = run!(tx, DeletePermissionsExcept { keep: plan.names });
        for (role, kind, scope, names) in [
            (
                RoleId::IDENTITY_ADMIN,
                RoleKind::IdentityAdmin,
                Scope::Organization,
                plan.identity_admin,
            ),
            (
                RoleId::GROUP_MAINTAINER,
                RoleKind::GroupMaintainer,
                Scope::Group,
                plan.group_maintainer,
            ),
        ] {
            run!(tx, DeleteRolePermissions { role });
            run!(
                tx,
                InsertRolePermissions {
                    role,
                    scope,
                    role_kind: kind,
                    names,
                }
            );
        }
        let subjects = run!(tx, AllSubjectIds);
        let end = TxEnd::Commit {
            output: SyncReport { upserted, deleted },
            report: AuthzReport {
                subjects,
                groups: Vec::new(),
            },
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::PERMISSIONS;
    use rebac::{Access, Scope as RebacScope};

    const fn spec(
        name: &'static str,
        scope: RebacScope,
        default_roles: &'static [BuiltinRole],
    ) -> PermissionSpec {
        PermissionSpec {
            name,
            scope,
            access: Access::Read,
            description: "",
            default_roles,
        }
    }

    #[test]
    fn permission_names() {
        assert!(is_permission_name("membership.members.read"));
        assert!(is_permission_name("a_1.b"));
        assert!(!is_permission_name(""));
        assert!(!is_permission_name("Membership.read"));
        assert!(!is_permission_name("membership..read"));
        assert!(!is_permission_name("membership.1read"));
        assert!(!is_permission_name(&"a".repeat(129)));
    }

    #[test]
    fn plans_the_declared_permissions() {
        let plan = SyncPlan::new(PERMISSIONS).unwrap();
        assert_eq!(plan.names.len(), 14);
        assert_eq!(plan.identity_admin.len(), 10);
        assert_eq!(plan.group_maintainer.len(), 4);
    }

    #[test]
    fn rejects_duplicates_and_misplaced_defaults() {
        let read = spec("x.read", RebacScope::Organization, &[]);
        assert!(matches!(
            SyncPlan::new(&[read, read]),
            Err(Error::InvalidInput)
        ));
        let misplaced = spec("x.group", RebacScope::Group, &[BuiltinRole::IdentityAdmin]);
        assert!(matches!(
            SyncPlan::new(&[misplaced]),
            Err(Error::InvalidInput)
        ));
    }
}
