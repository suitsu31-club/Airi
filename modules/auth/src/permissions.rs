//! The permissions this module checks. `manage-tool permissions sync`
//! writes [`PERMISSIONS`] to `membership.permission` and gives each to its
//! default built-in roles.

use rebac::{Access, BuiltinRole, Permission, PermissionSpec, Scope};

/// Every permission of this module.
pub const PERMISSIONS: &[PermissionSpec] = &[
    PermissionSpec::of::<ReadSessions>(),
    PermissionSpec::of::<WriteSessions>(),
];

/// A unit type implementing [`Permission`], documented with its description.
macro_rules! permission {
    ($ty:ident, $name:literal, $scope:ident, $access:ident, $role:ident, $description:literal) => {
        #[doc = $description]
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct $ty;

        impl Permission for $ty {
            const NAME: &'static str = $name;
            const SCOPE: Scope = Scope::$scope;
            const ACCESS: Access = Access::$access;
            const DESCRIPTION: &'static str = $description;
            const DEFAULT_ROLES: &'static [BuiltinRole] = &[BuiltinRole::$role];
        }
    };
}

permission!(
    ReadSessions,
    "auth.sessions.read",
    Organization,
    Read,
    IdentityAdmin,
    "Read any member's sessions."
);
permission!(
    WriteSessions,
    "auth.sessions.write",
    Organization,
    Write,
    IdentityAdmin,
    "End every session of any member."
);
