//! The predicates handlers prove before calling a guarded service.

use crate::caller::Caller;
use crate::permission::{Permission, PermissionSpec};
use crate::resolver::Resolver;
use crate::target::{Object, Target};
use std::marker::PhantomData;
use wakuwaku::proof::{CheckOrder, DeniedReason, Predicate, ValidateError};

/// A caller acting on an object: the subject of a permission proof.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action<O> {
    pub caller: Caller,
    pub object: O,
}

impl<O> Action<O> {
    pub const fn new(caller: Caller, object: O) -> Self {
        Self { caller, object }
    }
}

/// The caller holds the permission `P` on the object, as resolver `R`
/// decides. Only [`check`](Predicate::check) constructs it, so a
/// `Proven<Action<O>, Can<P, O, R>>` exists only after `R` allowed it.
pub struct Can<P, O, R>(Marker<(P, O, R)>);

/// Owns nothing and is `Send + Sync` whatever it marks.
type Marker<T> = PhantomData<fn() -> T>;

impl<P, O, R> std::fmt::Debug for Can<P, O, R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Can")
    }
}

impl<P, O, R> Predicate<Action<O>> for Can<P, O, R>
where
    P: Permission,
    O: Object,
    R: Resolver,
    R::IoError: Send,
{
    type Ctx = R;

    async fn check(
        subject: &Action<O>,
        ctx: &R,
        _: CheckOrder,
    ) -> Result<Self, ValidateError<R::IoError>> {
        ctx.resolve(
            &subject.caller,
            &PermissionSpec::of::<P>(),
            subject.object.target(),
        )
        .await?;
        Ok(Self(PhantomData))
    }
}

/// The object is not the caller.
pub static NOT_SELF: DeniedReason = DeniedReason("the target is not the caller");

/// The object is the caller itself. Denied with [`NOT_SELF`].
///
/// It reads nothing: it trusts the authentication path (`auth`'s
/// `Authenticator`) to mint a [`Caller`] only for an active subject. `R`
/// only fixes the context, so `IsSelf` combines with [`Can`]s of the same
/// resolver.
pub struct IsSelf<R>(PhantomData<fn() -> R>);

impl<R> std::fmt::Debug for IsSelf<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("IsSelf")
    }
}

impl<O, R> Predicate<Action<O>> for IsSelf<R>
where
    O: Object,
    R: Resolver,
    R::IoError: Send,
{
    type Ctx = R;

    async fn check(
        subject: &Action<O>,
        _: &R,
        _: CheckOrder,
    ) -> Result<Self, ValidateError<R::IoError>> {
        if subject.object.target() == Target::Subject(subject.caller.subject()) {
            Ok(Self(PhantomData))
        } else {
            Err(ValidateError::Deny(NOT_SELF))
        }
    }
}
