//! What a check is about.

use crate::caller::Subject;
use uuid::Uuid;

/// The thing a check is about, as the resolver sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    /// The whole organization.
    Organization,
    /// A group.
    Group(Uuid),
    /// A member or service account.
    Subject(Subject),
    /// A subject's place in a group: its membership, or its grants there.
    GroupSubject { group: Uuid, subject: Subject },
}

/// A domain object a check can be about.
pub trait Object: Send + Sync {
    /// What the resolver checks against.
    fn target(&self) -> Target;
}

impl Object for Target {
    fn target(&self) -> Target {
        *self
    }
}

/// The whole organization, as an [`Object`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Organization;

impl Object for Organization {
    fn target(&self) -> Target {
        Target::Organization
    }
}
