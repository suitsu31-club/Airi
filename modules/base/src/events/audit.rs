//! Topic `base_audit`: the audit log every module records to.
//!
//! A module builds an [`AuditRecord`] where the action happens and
//! publishes it as an [`AuditRecorded`];
//! [`AuditLogger`](crate::hooks::audit::AuditLogger) writes it to
//! `base.audit_record`, off the request path.
//!
//! **No record holds a secret, a token or a code.** The fields are IDs, the
//! client address and user agent, and [`details`](AuditRecord::detail) a
//! publisher fills with IDs, method names and reasons. Never put a value a
//! visitor typed (an identifier may be a mistyped password) or a bearer
//! secret (a sign-in flow's ID, a token) in one.

use kanau::{RkyvMessageDe, RkyvMessageSer};
use rebac::{Caller, Subject};
use std::hash::DefaultHasher;
use std::net::IpAddr;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;
use wakuwaku::iggy::{
    Event, EventAtomicOrdering, EventBody, EventTypeTag, IggySuperPartitionName, NonAssociative,
    PartitionKey, Publisher,
};

/// The longest user agent a record keeps, in characters.
pub const USER_AGENT_MAX_CHARS: usize = 512;

/// What a record says happened: `<module>.<object>.<verb>`, lowercase ASCII
/// segments of letters, digits and `_`, each starting with a letter, e.g.
/// `auth.sign_in.succeeded`.
///
/// Declare each action as a `const`, so a malformed name fails to compile:
///
/// ```
/// use base::events::audit::AuditAction;
///
/// pub const SIGNED_IN: AuditAction = AuditAction::new("auth.sign_in.succeeded");
/// ```
///
/// ```compile_fail
/// use base::events::audit::AuditAction;
///
/// pub const BAD: AuditAction = AuditAction::new("Auth.SignIn");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuditAction(&'static str);

impl AuditAction {
    /// The action named `name`. Fails to compile in a `const` when `name`
    /// is malformed.
    pub const fn new(name: &'static str) -> Self {
        assert!(is_action_name(name), "malformed audit action name");
        Self(name)
    }

    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

/// Whether `name` has the form [`AuditAction`] describes, which
/// `base.audit_record` also checks.
pub const fn is_action_name(name: &str) -> bool {
    let mut rest = name.as_bytes();
    let mut dotted = false;
    let mut at_segment_start = true;
    while let [byte, tail @ ..] = rest {
        let byte = *byte;
        if at_segment_start {
            if !byte.is_ascii_lowercase() {
                return false;
            }
            at_segment_start = false;
        } else if byte == b'.' {
            at_segment_start = true;
            dotted = true;
        } else if !(byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_') {
            return false;
        }
        rest = tail;
    }
    !at_segment_start && dotted
}

/// A member or a service account, as a record names it.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    RkyvMessageSer,
    RkyvMessageDe,
)]
pub enum AuditSubject {
    Member(Uuid),
    ServiceAccount(Uuid),
}

impl From<Subject> for AuditSubject {
    fn from(subject: Subject) -> Self {
        match subject {
            Subject::Member(id) => Self::Member(id),
            Subject::ServiceAccount(id) => Self::ServiceAccount(id),
        }
    }
}

impl From<AuditSubject> for Subject {
    fn from(subject: AuditSubject) -> Self {
        match subject {
            AuditSubject::Member(id) => Self::Member(id),
            AuditSubject::ServiceAccount(id) => Self::ServiceAccount(id),
        }
    }
}

/// Routes records to `base_audit`: those of one subject by its ID, the
/// others by their own. `DefaultHasher` is stable while every publisher
/// uses the pinned toolchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AuditKey(pub Uuid);

impl PartitionKey for AuditKey {
    type PartitionMerge = DefaultHasher;
    const SUPER_PARTITION_NAME: IggySuperPartitionName = IggySuperPartitionName("base_audit");
}

/// **Public event**: something an operator may need to account for
/// happened. Build it with [`AuditRecord`]; the fields mirror
/// `base.audit_record`.
///
/// Published by: `auth` (sign-ins, credentials, sessions, upstream
/// providers), `connection` (consents)
/// Consumed by: `base` ([`AuditLogger`](crate::hooks::audit::AuditLogger):
/// writes it)
/// Route: topic `base_audit`, type tag `1`, keyed by [`AuditKey`]
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    RkyvMessageSer,
    RkyvMessageDe,
)]
pub struct AuditRecorded {
    /// UUID v7, drawn when it happened.
    pub id: Uuid,
    pub occurred_at_unix_ms: i64,
    /// An [`AuditAction`].
    pub action: String,
    pub actor: Option<AuditSubject>,
    /// The actor's session or service-account secret.
    pub credential: Option<Uuid>,
    pub subject: Option<AuditSubject>,
    pub flow: Option<Uuid>,
    pub ip: Option<IpAddr>,
    /// At most [`USER_AGENT_MAX_CHARS`] characters.
    pub user_agent: Option<String>,
    /// A JSON object.
    pub details: String,
}

impl EventBody for AuditRecorded {}

impl Event for AuditRecorded {
    const TYPE_TAG: EventTypeTag = EventTypeTag::new(1);
    type Key = AuditKey;
    type Algebra = NonAssociative;

    fn key(&self) -> AuditKey {
        AuditKey(match self.subject {
            Some(AuditSubject::Member(id) | AuditSubject::ServiceAccount(id)) => id,
            None => self.id,
        })
    }

    fn atomic_ordering(&self) -> EventAtomicOrdering {
        EventAtomicOrdering::Relaxed
    }
}

/// An audit record being built: what happened now, then who did it, to
/// whom, from where and with what. Publish it as an [`AuditRecorded`].
#[derive(Debug, Clone)]
pub struct AuditRecord {
    id: Uuid,
    occurred_at: SystemTime,
    action: AuditAction,
    actor: Option<Subject>,
    credential: Option<Uuid>,
    subject: Option<Subject>,
    flow: Option<Uuid>,
    ip: Option<IpAddr>,
    user_agent: Option<String>,
    details: serde_json::Map<String, serde_json::Value>,
}

impl AuditRecord {
    /// `action` happening now, by nobody in particular.
    pub fn new(action: AuditAction) -> Self {
        Self {
            id: Uuid::now_v7(),
            occurred_at: SystemTime::now(),
            action,
            actor: None,
            credential: None,
            subject: None,
            flow: None,
            ip: None,
            user_agent: None,
            details: serde_json::Map::new(),
        }
    }

    /// Done by `caller`, with the session or secret it called with.
    pub fn caller(self, caller: &Caller) -> Self {
        Self {
            actor: Some(caller.subject()),
            credential: Some(caller.credential()),
            ..self
        }
    }

    /// Done by `actor`, holding `credential` (`None` when it acted without
    /// one, e.g. while enrolling).
    pub fn actor(self, actor: Subject, credential: Option<Uuid>) -> Self {
        Self {
            actor: Some(actor),
            credential,
            ..self
        }
    }

    /// About the account of `subject`.
    pub fn subject(self, subject: Subject) -> Self {
        Self {
            subject: Some(subject),
            ..self
        }
    }

    /// In the sign-in flow `flow` (its audit ID, not its secret ID).
    pub fn flow(self, flow: Uuid) -> Self {
        Self {
            flow: Some(flow),
            ..self
        }
    }

    /// From the client at `ip` with `user_agent`, as the web server saw
    /// it. The user agent is kept up to [`USER_AGENT_MAX_CHARS`].
    pub fn client(self, ip: IpAddr, user_agent: Option<&str>) -> Self {
        Self {
            ip: Some(ip),
            user_agent: user_agent.map(|agent| agent.chars().take(USER_AGENT_MAX_CHARS).collect()),
            ..self
        }
    }

    /// Publish it as an [`AuditRecorded`].
    pub async fn publish(self, publisher: &Publisher) -> Result<(), wakuwaku::iggy::error::Error> {
        publisher.publish(AuditRecorded::from(self)).await
    }

    /// Adds `key` to the details. Never a secret: see the [module](self).
    pub fn detail(mut self, key: &'static str, value: impl Into<serde_json::Value>) -> Self {
        self.details.insert(key.to_owned(), value.into());
        self
    }
}

impl From<AuditRecord> for AuditRecorded {
    fn from(record: AuditRecord) -> Self {
        let occurred_at_unix_ms = record
            .occurred_at
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
            });
        Self {
            id: record.id,
            occurred_at_unix_ms,
            action: record.action.as_str().to_owned(),
            actor: record.actor.map(AuditSubject::from),
            credential: record.credential,
            subject: record.subject.map(AuditSubject::from),
            flow: record.flow,
            ip: record.ip,
            user_agent: record.user_agent,
            details: serde_json::Value::Object(record.details).to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_names_are_dotted_lowercase_segments() {
        for name in [
            "auth.sign_in.succeeded",
            "base.config.changed",
            "a.b",
            "auth.totp2.removed",
        ] {
            assert!(is_action_name(name), "{name} should be valid");
        }
        for name in [
            "",
            "auth",
            "auth.",
            ".auth.x",
            "auth..x",
            "Auth.sign_in",
            "auth.sign-in",
            "auth._x",
            "auth.1x",
            "auth.sign in",
        ] {
            assert!(!is_action_name(name), "{name:?} should be invalid");
        }
    }

    #[test]
    fn a_long_user_agent_is_cut_to_its_first_characters() {
        let agent = "é".repeat(USER_AGENT_MAX_CHARS + 1);
        let event = AuditRecorded::from(
            AuditRecord::new(AuditAction::new("a.b"))
                .client(IpAddr::from([127, 0, 0, 1]), Some(&agent)),
        );
        let kept = event.user_agent.unwrap_or_default();
        assert_eq!(kept.chars().count(), USER_AGENT_MAX_CHARS);
        assert!(agent.starts_with(&kept));
    }
}
