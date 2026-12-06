//! The permissions this module checks. `manage-tool permissions sync`
//! writes [`PERMISSIONS`] to `membership.permission` and gives each to its
//! default built-in roles.

use rebac::{Access, BuiltinRole, Permission, PermissionSpec, Scope};

/// Every permission of this module.
pub const PERMISSIONS: &[PermissionSpec] = &[
    PermissionSpec::of::<ReadApplications>(),
    PermissionSpec::of::<WriteApplications>(),
    PermissionSpec::of::<ReadSigningKeys>(),
    PermissionSpec::of::<WriteSigningKeys>(),
    PermissionSpec::of::<ReadWebhooks>(),
    PermissionSpec::of::<WriteWebhooks>(),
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
    ReadApplications,
    "connection.applications.read",
    Organization,
    Read,
    IdentityAdmin,
    "Read every application and its OIDC client."
);
permission!(
    WriteApplications,
    "connection.applications.write",
    Organization,
    Write,
    IdentityAdmin,
    "Register, change and delete applications, and rotate their client secrets."
);
permission!(
    ReadSigningKeys,
    "connection.signing_keys.read",
    Organization,
    Read,
    IdentityAdmin,
    "List the keys that sign tokens and the SAML signing certificates."
);
permission!(
    WriteSigningKeys,
    "connection.signing_keys.write",
    Organization,
    Write,
    IdentityAdmin,
    "Rotate the keys that sign tokens and the SAML signing certificate."
);
permission!(
    ReadWebhooks,
    "connection.webhooks.read",
    Organization,
    Read,
    IdentityAdmin,
    "Read the webhook endpoints and their delivery logs."
);
permission!(
    WriteWebhooks,
    "connection.webhooks.write",
    Organization,
    Write,
    IdentityAdmin,
    "Register, change, test and delete webhook endpoints, and rotate their secrets."
);
