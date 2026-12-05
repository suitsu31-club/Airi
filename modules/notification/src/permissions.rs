//! The permissions this module checks. `manage-tool permissions sync`
//! writes [`PERMISSIONS`] to `membership.permission` and gives each to its
//! default built-in roles.

use rebac::{Access, BuiltinRole, Permission, PermissionSpec, Scope};

/// Every permission of this module.
pub const PERMISSIONS: &[PermissionSpec] = &[
    PermissionSpec::of::<ReadMail>(),
    PermissionSpec::of::<WriteMail>(),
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
    ReadMail,
    "notification.mail.read",
    Organization,
    Read,
    IdentityAdmin,
    "Read the mail transport, the senders (without their credentials) and which sender notices go out as."
);
permission!(
    WriteMail,
    "notification.mail.write",
    Organization,
    Write,
    IdentityAdmin,
    "Switch the mail transport, add, change and disable senders, set their credentials, pick the notice sender and send test messages."
);
