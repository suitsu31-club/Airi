//! The permissions this module checks. `manage-tool permissions sync`
//! writes [`PERMISSIONS`] to `membership.permission` and gives each to its
//! default built-in roles.

use rebac::{Access, BuiltinRole, Permission, PermissionSpec, Scope};

/// Every permission of this module.
pub const PERMISSIONS: &[PermissionSpec] = &[
    PermissionSpec::of::<ReadSessions>(),
    PermissionSpec::of::<WriteSessions>(),
    PermissionSpec::of::<ReadServiceAccountSecrets>(),
    PermissionSpec::of::<WriteServiceAccountSecrets>(),
    PermissionSpec::of::<ReadUpstreamProviders>(),
    PermissionSpec::of::<WriteUpstreamProviders>(),
    PermissionSpec::of::<ReadAuditLog>(),
    PermissionSpec::of::<WriteEnrolmentLinks>(),
    PermissionSpec::of::<ReadSignInSettings>(),
    PermissionSpec::of::<WriteSignInSettings>(),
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
permission!(
    ReadServiceAccountSecrets,
    "auth.service_account_secrets.read",
    Organization,
    Read,
    IdentityAdmin,
    "List a service account's secrets."
);
permission!(
    WriteServiceAccountSecrets,
    "auth.service_account_secrets.write",
    Organization,
    Write,
    IdentityAdmin,
    "Issue, rotate and revoke a service account's secrets."
);
permission!(
    ReadUpstreamProviders,
    "auth.upstream_providers.read",
    Organization,
    Read,
    IdentityAdmin,
    "List the upstream identity providers members sign in through, with their settings."
);
permission!(
    WriteUpstreamProviders,
    "auth.upstream_providers.write",
    Organization,
    Write,
    IdentityAdmin,
    "Add, change, disable and delete upstream identity providers, and set their client secrets."
);
permission!(
    ReadAuditLog,
    "auth.audit_log.read",
    Organization,
    Read,
    IdentityAdmin,
    "Read the audit log of every module."
);
permission!(
    WriteEnrolmentLinks,
    "auth.enrolment_links.write",
    Organization,
    Write,
    IdentityAdmin,
    "Issue an invited member a link to enrol its first credential."
);
permission!(
    ReadSignInSettings,
    "auth.settings.read",
    Organization,
    Read,
    IdentityAdmin,
    "Read the sign-in policy and session lifetimes."
);
permission!(
    WriteSignInSettings,
    "auth.settings.write",
    Organization,
    Write,
    IdentityAdmin,
    "Change the sign-in policy and session lifetimes."
);
