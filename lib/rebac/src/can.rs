//! The predicates handlers prove before calling a guarded service.

use crate::caller::Caller;
use crate::permission::{Permission, PermissionSpec};
use crate::resolver::Resolver;
use crate::target::{Object, Target};
use std::marker::PhantomData;
use std::time::{Duration, SystemTime};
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

/// The caller authenticated too long ago for the operation.
pub static STALE_AUTHENTICATION: DeniedReason = DeniedReason("the caller must authenticate again");

/// Step-up: the caller proved who they are at most `MAX_AGE_SECS` seconds
/// ago. Denied with [`STALE_AUTHENTICATION`]; signing in again, or
/// completing a step-up (`auth`'s sign-in flow), satisfies it.
///
/// It reads only the [`Caller`]. `R` only fixes the context, so it
/// combines with [`Can`]s of the same resolver:
/// `And<Can<P, O, R>, AuthenticatedWithin<R, 300>>`.
pub struct AuthenticatedWithin<R, const MAX_AGE_SECS: u64>(PhantomData<fn() -> R>);

impl<R, const MAX_AGE_SECS: u64> std::fmt::Debug for AuthenticatedWithin<R, MAX_AGE_SECS> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AuthenticatedWithin<{MAX_AGE_SECS}>")
    }
}

/// Whether an authentication at `authenticated_at` is at most `max_age`
/// old at `now`. One the clock puts after `now` is fresh.
fn is_fresh(authenticated_at: SystemTime, now: SystemTime, max_age: Duration) -> bool {
    now.duration_since(authenticated_at)
        .is_ok_and(|age| age <= max_age)
        || authenticated_at > now
}

impl<O, R, const MAX_AGE_SECS: u64> Predicate<Action<O>> for AuthenticatedWithin<R, MAX_AGE_SECS>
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
        if is_fresh(
            subject.caller.authenticated_at(),
            SystemTime::now(),
            Duration::from_secs(MAX_AGE_SECS),
        ) {
            Ok(Self(PhantomData))
        } else {
            Err(ValidateError::Deny(STALE_AUTHENTICATION))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_authentication_is_fresh_up_to_its_max_age() {
        let signed_in = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        let max_age = Duration::from_secs(300);

        assert!(is_fresh(signed_in, signed_in, max_age));
        assert!(is_fresh(signed_in, signed_in + max_age, max_age));
        assert!(!is_fresh(
            signed_in,
            signed_in + max_age + Duration::from_millis(1),
            max_age
        ));
        // The clock stepped back since the sign-in.
        assert!(is_fresh(
            signed_in,
            signed_in - Duration::from_secs(5),
            max_age
        ));
    }
}
