//! The `api` class: the gRPC services of `app.membership.api`.
//!
//! One impl struct per service, each holding its service and the
//! [`PermissionResolver`] its guards are proven with:
//!
//! - [`MemberRpc`] — `MemberService`;
//! - [`ServiceAccountRpc`] — `ServiceAccountService`;
//! - [`GroupRpc`] — `GroupService`;
//! - [`RoleRpc`] — `RoleService`.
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
//! 4. prove the guard with `prove(Action::new(caller, object), &resolver,
//!    CheckOrder::Sequential)` — a denial is `PERMISSION_DENIED`;
//! 5. call the service and encode its answer.
//!
//! Business rules stay in [`services`](crate::services); handlers only
//! translate between the wire and the domain.

mod convert;
mod group;
mod member;
mod role;
mod service_account;

pub use group::GroupRpc;
pub use member::MemberRpc;
pub use role::RoleRpc;
pub use service_account::ServiceAccountRpc;

use crate::services::resolver::PermissionResolver;
use base::Error;
use rebac::{Action, Caller, Object};
use wakuwaku::proof::{CheckOrder, Predicate, Proven, prove};

/// Prove `P` for `caller` acting on `object`; a denial is
/// `PermissionsDenied`.
async fn guard<O, P>(
    resolver: &PermissionResolver,
    caller: Caller,
    object: O,
) -> Result<Proven<Action<O>, P>, Error>
where
    O: Object,
    P: Predicate<Action<O>, Ctx = PermissionResolver>,
{
    prove::<_, P>(
        Action::new(caller, object),
        resolver,
        CheckOrder::Sequential,
    )
    .await
    .map_err(Error::from)
}
