//! The decision procedure behind [`Can`](crate::Can).

use crate::caller::Caller;
use crate::permission::PermissionSpec;
use crate::target::Target;
use wakuwaku::proof::{ValidateContext, ValidateError};

/// Decides whether a caller holds a permission on a target.
///
/// One implementation exists (in `membership`); every [`Can`](crate::Can)
/// of one rule uses the same resolver as its context, so the rule's
/// predicates combine with [`And`](wakuwaku::proof::And) and
/// [`Or`](wakuwaku::proof::Or).
pub trait Resolver: ValidateContext + Clone + Send + Sync {
    /// `Ok(())` allows; [`ValidateError::Deny`] denies with the reason;
    /// [`ValidateError::IoError`] means it could not be decided.
    fn resolve(
        &self,
        caller: &Caller,
        permission: &PermissionSpec,
        target: Target,
    ) -> impl Future<Output = Result<(), ValidateError<Self::IoError>>> + Send;
}
