//! The `api` class: the gRPC services of `app.membership.api`.
//!
//! One impl struct per service, each holding its service and the
//! [`PermissionResolver`] its guards are proven with:
//!
//! - [`MemberRpc`] — `MemberService`;
//! - [`ServiceAccountRpc`] — `ServiceAccountService`;
//! - [`GroupRpc`] — `GroupService`;
//! - [`RoleRpc`] — `RoleService`;
//! - [`InvitationRpc`] — `InvitationService`;
//! - [`AccessRuleRpc`] — `AccessRuleService`;
//! - [`JoinRequestRpc`] — `JoinRequestService`;
//! - [`SiteSettingsRpc`] — `SiteSettingsService`.
//!
//! `app-server` mounts them on its api listener as
//! `MemberServiceServer::new(MemberRpc::new(members, resolver))`.
//!
//! Every handler runs the same sequence:
//!
//! 1. `base::rpc::caller(&request)?` — `UNAUTHENTICATED` without a caller;
//! 2. decode the request ([`convert`]): a bad UUID, enum or missing field is
//!    `INVALID_ARGUMENT`;
//! 3. prove the typed values with their `PureVerifier`s (a denial is
//!    `INVALID_ARGUMENT`);
//! 4. prove the guard with [`base::rpc::guard`] — a denial is
//!    `PERMISSION_DENIED`;
//! 5. call the service and encode its answer.
//!
//! Business rules stay in [`services`](crate::services); handlers only
//! translate between the wire and the domain.

mod access_rule;
pub(crate) mod convert;
mod group;
mod invitation;
mod join_request;
mod member;
mod role;
mod service_account;
mod site;

pub use access_rule::AccessRuleRpc;
pub use group::GroupRpc;
pub use invitation::InvitationRpc;
pub use join_request::JoinRequestRpc;
pub use member::MemberRpc;
pub use role::RoleRpc;
pub use service_account::ServiceAccountRpc;
pub use site::SiteSettingsRpc;
