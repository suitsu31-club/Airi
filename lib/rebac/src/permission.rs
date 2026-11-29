//! Permissions, declared in code by the module that checks them.

/// What a permission applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope {
    /// Everywhere; granted by organization-scoped roles.
    Organization,
    /// One group and every group under it; granted by group-scoped roles.
    Group,
}

/// Whether a permission only reads. The `secret` role allows every
/// [`Read`](Access::Read) check and nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Access {
    Read,
    Write,
}

/// A built-in role whose permissions are declared in code, by listing it in
/// [`Permission::DEFAULT_ROLES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BuiltinRole {
    /// Organization-scoped: manages members, groups, roles and grants.
    IdentityAdmin,
    /// Group-scoped: manages a group and every group under it.
    GroupMaintainer,
}

/// A permission: a unit type naming one kind of check.
///
/// `manage-tool permissions sync` writes every declared permission to the
/// database, and gives it to its [`DEFAULT_ROLES`](Self::DEFAULT_ROLES).
pub trait Permission: Send + Sync + 'static {
    /// Dot-separated lowercase segments, e.g. `membership.members.read`.
    const NAME: &'static str;
    const SCOPE: Scope;
    const ACCESS: Access;
    const DESCRIPTION: &'static str;
    /// The built-in roles that hold it. Each must have the same scope.
    const DEFAULT_ROLES: &'static [BuiltinRole];
}

/// A [`Permission`] as a value, for resolvers and the permission sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PermissionSpec {
    pub name: &'static str,
    pub scope: Scope,
    pub access: Access,
    pub description: &'static str,
    pub default_roles: &'static [BuiltinRole],
}

impl PermissionSpec {
    /// The spec of `P`.
    pub const fn of<P: Permission>() -> Self {
        Self {
            name: P::NAME,
            scope: P::SCOPE,
            access: P::ACCESS,
            description: P::DESCRIPTION,
            default_roles: P::DEFAULT_ROLES,
        }
    }
}
