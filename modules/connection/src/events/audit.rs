//! What `connection` records in the audit log: the actions it publishes to
//! `base_audit` as [`AuditRecorded`](base::events::audit::AuditRecorded),
//! built with [`AuditRecord`](base::events::audit::AuditRecord). The topic
//! is `base`'s, so nothing is added to [`TOPICS`](super::TOPICS).
//!
//! Published by: `connection` (its services, where each action happens)
//! Consumed by: `base` (`AuditLogger`: writes them)

use base::events::audit::AuditAction;

/// A member revoked its consent to an application. Actor and subject: the
/// member. Details: `application_id`.
pub const CONSENT_REVOKED: AuditAction = AuditAction::new("connection.consent.revoked");
