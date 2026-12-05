//! The permissions this module checks. `manage-tool permissions sync`
//! writes [`PERMISSIONS`] to `membership.permission` and gives each to its
//! default built-in roles.

use rebac::{Access, BuiltinRole, Permission, PermissionSpec, Scope};

/// Every permission of this module.
pub const PERMISSIONS: &[PermissionSpec] = &[
    PermissionSpec::of::<ReadMembers>(),
    PermissionSpec::of::<WriteMembers>(),
    PermissionSpec::of::<ChangeUsername>(),
    PermissionSpec::of::<ReadServiceAccounts>(),
    PermissionSpec::of::<WriteServiceAccounts>(),
    PermissionSpec::of::<ReadGroups>(),
    PermissionSpec::of::<WriteGroups>(),
    PermissionSpec::of::<ReadRoles>(),
    PermissionSpec::of::<WriteRoles>(),
    PermissionSpec::of::<WriteGrants>(),
    PermissionSpec::of::<ReadGroup>(),
    PermissionSpec::of::<WriteGroup>(),
    PermissionSpec::of::<WriteGroupMembers>(),
    PermissionSpec::of::<WriteGroupGrants>(),
    PermissionSpec::of::<ReadAccessRules>(),
    PermissionSpec::of::<WriteAccessRules>(),
    PermissionSpec::of::<ReadSite>(),
    PermissionSpec::of::<WriteSite>(),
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
    ReadMembers,
    "membership.members.read",
    Organization,
    Read,
    IdentityAdmin,
    "Read any member's profile and list members."
);
permission!(
    WriteMembers,
    "membership.members.write",
    Organization,
    Write,
    IdentityAdmin,
    "Create, edit, suspend, delete and restore members, and manage their contact addresses."
);
permission!(
    ChangeUsername,
    "membership.members.change_username",
    Organization,
    Write,
    IdentityAdmin,
    "Change any member's username."
);
permission!(
    ReadServiceAccounts,
    "membership.service_accounts.read",
    Organization,
    Read,
    IdentityAdmin,
    "Read and list service accounts."
);
permission!(
    WriteServiceAccounts,
    "membership.service_accounts.write",
    Organization,
    Write,
    IdentityAdmin,
    "Create, edit, suspend, delete and restore service accounts."
);
permission!(
    ReadGroups,
    "membership.groups.read",
    Organization,
    Read,
    IdentityAdmin,
    "Read every group, its members, and anyone's groups."
);
permission!(
    WriteGroups,
    "membership.groups.write",
    Organization,
    Write,
    IdentityAdmin,
    "Create, edit, move and delete any group, and manage its members."
);
permission!(
    ReadRoles,
    "membership.roles.read",
    Organization,
    Read,
    IdentityAdmin,
    "Read roles, permissions, grants and anyone's effective permissions."
);
permission!(
    WriteRoles,
    "membership.roles.write",
    Organization,
    Write,
    IdentityAdmin,
    "Create, edit and delete custom roles."
);
permission!(
    WriteGrants,
    "membership.grants.write",
    Organization,
    Write,
    IdentityAdmin,
    "Grant and revoke any role except root and secret, anywhere."
);
permission!(
    ReadGroup,
    "membership.group.read",
    Group,
    Read,
    GroupMaintainer,
    "Read a group and its members, and the groups under it."
);
permission!(
    WriteGroup,
    "membership.group.write",
    Group,
    Write,
    GroupMaintainer,
    "Edit a group, and create, move and delete the groups under it."
);
permission!(
    WriteGroupMembers,
    "membership.group.members.write",
    Group,
    Write,
    GroupMaintainer,
    "Add and remove members of a group and of the groups under it."
);
permission!(
    WriteGroupGrants,
    "membership.group.grants.write",
    Group,
    Write,
    GroupMaintainer,
    "Grant group roles in a group and the groups under it, within the granter's own permissions there."
);
permission!(
    ReadAccessRules,
    "membership.access_rules.read",
    Organization,
    Read,
    IdentityAdmin,
    "Read who may use any resource, such as an application."
);
permission!(
    WriteAccessRules,
    "membership.access_rules.write",
    Organization,
    Write,
    IdentityAdmin,
    "Change who may use any resource, such as an application."
);
permission!(
    ReadSite,
    "membership.site.read",
    Organization,
    Read,
    IdentityAdmin,
    "Read the site's settings: its name, description, registration mode, default locale and web origin."
);
permission!(
    WriteSite,
    "membership.site.write",
    Organization,
    Write,
    IdentityAdmin,
    "Change the site's settings, including the origin the web frontend is served from."
);
