//! What the services' guards are about, and the rule shapes they take.
//!
//! Every guard is a `Proven<Action<O>, Pred>` ([`Guard`]) whose predicates
//! all use [`PermissionResolver`] as context, so they combine with
//! [`Or`]. The handler proves it; the service reads the evidence when a
//! rule depends on *how* the check held ([`via_organization`],
//! [`via_permission`]).

use crate::entities::db::access_rule::ResourceKey;
use crate::entities::db::group::GroupId;
use crate::entities::db::member::MemberId;
use crate::entities::db::service_account::ServiceAccountId;
use crate::services::resolver::{PermissionResolver, SUBJECT_INACTIVE};
use base::Error;
use rebac::{Action, Caller, Can, IsSelf, Object, Subject, Target};
use std::time::SystemTime;
use wakuwaku::proof::{CheckOrder, DeniedReason, Or, Predicate, Proven, ValidateError};

/// A member.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemberObject(pub MemberId);

impl Object for MemberObject {
    fn target(&self) -> Target {
        Target::Subject(Subject::Member(self.0.0))
    }
}

/// A service account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServiceAccountObject(pub ServiceAccountId);

impl Object for ServiceAccountObject {
    fn target(&self) -> Target {
        Target::Subject(Subject::ServiceAccount(self.0.0))
    }
}

/// A member or a service account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubjectObject(pub Subject);

impl Object for SubjectObject {
    fn target(&self) -> Target {
        Target::Subject(self.0)
    }
}

/// A group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupObject(pub GroupId);

impl Object for GroupObject {
    fn target(&self) -> Target {
        Target::Group(self.0.0)
    }
}

/// A subject's place in a group: its membership, or its grants there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupSubjectObject {
    pub group: GroupId,
    pub subject: Subject,
}

impl Object for GroupSubjectObject {
    fn target(&self) -> Target {
        Target::GroupSubject {
            group: self.group.0,
            subject: self.subject,
        }
    }
}

/// The holder of an organization grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HolderObject {
    Subject(Subject),
    Group(GroupId),
}

impl Object for HolderObject {
    fn target(&self) -> Target {
        match *self {
            Self::Subject(subject) => Target::Subject(subject),
            Self::Group(group) => Target::Group(group.0),
        }
    }
}

/// A resource another module owns, as its access rule names it. Not a
/// target of its own: organization permissions decide over it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceObject(pub ResourceKey);

impl Object for ResourceObject {
    fn target(&self) -> Target {
        Target::Organization
    }
}

/// The caller isn't the resource's owner, or the resource has no rule.
pub static NOT_OWNER: DeniedReason = DeniedReason("the caller does not own the resource");

/// The caller is the owner its access rule names, and active. Denied with
/// [`NOT_OWNER`] or [`SUBJECT_INACTIVE`].
#[derive(Debug)]
pub struct OwnsResource(());

impl Predicate<Action<ResourceObject>> for OwnsResource {
    type Ctx = PermissionResolver;

    async fn check(
        subject: &Action<ResourceObject>,
        ctx: &PermissionResolver,
        _: CheckOrder,
    ) -> Result<Self, ValidateError<Error>> {
        let caller = subject.caller.subject();
        let rule = ctx
            .access_rule(&subject.object.0)
            .await
            .map_err(ValidateError::IoError)?;
        if !rule.is_some_and(|rule| rule.owner == Some(caller.id())) {
            return Err(ValidateError::Deny(NOT_OWNER));
        }
        let authz = ctx
            .authz(caller, SystemTime::now())
            .await
            .map_err(ValidateError::IoError)?;
        if authz.active {
            Ok(Self(()))
        } else {
            Err(ValidateError::Deny(SUBJECT_INACTIVE))
        }
    }
}

type Res = PermissionResolver;

/// The caller holds `P` on the object.
pub type Allowed<P, O> = Can<P, O, Res>;
/// The object is the caller, or the caller holds `P` on it.
pub type SelfOr<P, O> = Or<IsSelf<Res>, Can<P, O, Res>>;
/// The caller holds the organization permission `Po`, or the group
/// permission `Pg` on the object's group.
pub type OrgOrGroup<Po, Pg, O> = Or<Can<Po, O, Res>, Can<Pg, O, Res>>;
/// The caller owns the resource, or holds `P` on it.
pub type OwnerOr<P, O> = Or<OwnsResource, Can<P, O, Res>>;
/// A guard: the caller acting on `O`, proven to satisfy `Pred`.
pub type Guard<O, Pred> = Proven<Action<O>, Pred>;

/// Whether an [`OrgOrGroup`] guard held through its organization
/// permission (rules that bind maintainers don't apply then).
pub fn via_organization<A, B, T>(proof: &Proven<T, Or<A, B>>) -> bool {
    matches!(proof.evidence(), Or::Left(_) | Or::Both(..))
}

/// Whether a [`SelfOr`] guard held through its permission, not only because
/// the caller acts on itself.
pub fn via_permission<A, B, T>(proof: &Proven<T, Or<A, B>>) -> bool {
    matches!(proof.evidence(), Or::Right(_) | Or::Both(..))
}

/// Two guards of one input come from the same caller; `InvalidInput`
/// otherwise.
pub fn same_caller(a: &Caller, b: &Caller) -> Result<(), Error> {
    if a.subject() == b.subject() {
        Ok(())
    } else {
        Err(Error::InvalidInput)
    }
}
