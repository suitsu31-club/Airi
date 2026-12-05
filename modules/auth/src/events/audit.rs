//! What `auth` records in the audit log: the actions it publishes to
//! `base_audit` as [`AuditRecorded`](base::events::audit::AuditRecorded),
//! built with [`AuditRecord`](base::events::audit::AuditRecord).
//!
//! Each action says who its actor and subject are and which details it
//! carries. A record made on the `edge` listener has the client's address
//! and user agent; one made on the `api` listener has neither, and its
//! credential names the session whose sign-in record has them. Method
//! names in details are those of `auth.session.auth_methods`
//! (`password`, `passkey`, …).
//!
//! Published by: `auth` (its services, where each action happens)
//! Consumed by: `base` (`AuditLogger`: writes them)

use base::events::audit::AuditAction;

/// A sign-in completed and created a session. Actor and subject: the
/// member; credential: the new session. Details: `methods` (every method
/// the flow counted), `enrolment` (the member enrolled its first
/// credential in this flow).
pub const SIGN_IN_SUCCEEDED: AuditAction = AuditAction::new("auth.sign_in.succeeded");

/// A step-up completed. Actor and subject: the member; credential: the
/// session it refreshed. Details: `methods`.
pub const STEP_UP_SUCCEEDED: AuditAction = AuditAction::new("auth.step_up.succeeded");

/// A credential checked in a sign-in or step-up flow did not count. No
/// actor; subject: the member the flow had identified, if any. Details:
/// `method`, `reason` (`wrong_credential`, or `other_member`: it was
/// another member's than the flow's), `step_up`.
pub const SIGN_IN_FAILED: AuditAction = AuditAction::new("auth.sign_in.failed");

/// A flow met the sign-in policy, but its member may not sign in: it is not
/// active, or holds root while `@auth/policy` forbids root sign-in. No
/// actor; subject: the member. Details: `methods`, `step_up`.
pub const SIGN_IN_REFUSED: AuditAction = AuditAction::new("auth.sign_in.refused");

/// Repeated failures locked a sign-in identifier. No actor; subject: the
/// member it names, if any. Details: `locked_until_unix_ms`.
pub const SIGN_IN_LOCKED: AuditAction = AuditAction::new("auth.sign_in.locked");

/// A session ended before it ran out. Actor: whoever ended it, none when
/// the system did (the member was suspended or deleted); subject: the
/// session's member. Details: `session_id`, `reason` (`by_member`,
/// `by_administrator`, `member_suspended`, `member_deleted`,
/// `password_changed`). Sessions that run out are not recorded.
pub const SESSION_REVOKED: AuditAction = AuditAction::new("auth.session.revoked");

/// A passkey was registered. Actor and subject: the member. Details:
/// `passkey_id`, `enrolment`.
pub const PASSKEY_ADDED: AuditAction = AuditAction::new("auth.passkey.added");

/// A passkey was removed. Actor and subject: the member. Details:
/// `passkey_id`.
pub const PASSKEY_REMOVED: AuditAction = AuditAction::new("auth.passkey.removed");

/// A password was set, the first or a new one. Actor and subject: the
/// member. Details: `enrolment`, `sessions_ended` (unless enrolling).
pub const PASSWORD_SET: AuditAction = AuditAction::new("auth.password.set");

/// TOTP was enrolled, replacing any earlier secret and recovery codes.
/// Actor and subject: the member.
pub const TOTP_ENROLLED: AuditAction = AuditAction::new("auth.totp.enrolled");

/// TOTP and the recovery codes were removed. Actor and subject: the member.
pub const TOTP_REMOVED: AuditAction = AuditAction::new("auth.totp.removed");

/// New recovery codes replaced the old ones. Actor and subject: the member.
pub const RECOVERY_CODES_REGENERATED: AuditAction =
    AuditAction::new("auth.recovery_codes.regenerated");

/// An account at an upstream provider was linked. Actor and subject: the
/// member. Details: `identity_id`, `provider_id`, `enrolment`.
pub const UPSTREAM_IDENTITY_LINKED: AuditAction = AuditAction::new("auth.upstream_identity.linked");

/// An upstream account was unlinked. Actor and subject: the member.
/// Details: `identity_id`.
pub const UPSTREAM_IDENTITY_UNLINKED: AuditAction =
    AuditAction::new("auth.upstream_identity.unlinked");

/// A contact address was verified with a mailed code or link, so codes
/// mailed to it can sign in. Actor and subject: the member. Details:
/// `address_id`.
pub const CONTACT_ADDRESS_VERIFIED: AuditAction = AuditAction::new("auth.contact_address.verified");

/// A service account was issued a secret. Actor: the caller; subject: the
/// service account. Details: `secret_id`.
pub const SERVICE_ACCOUNT_SECRET_CREATED: AuditAction =
    AuditAction::new("auth.service_account_secret.created");

/// A service account's secret was rotated. Actor: the caller; subject: the
/// service account. Details: `secret_id` (the new one), `rotated_secret_id`.
pub const SERVICE_ACCOUNT_SECRET_ROTATED: AuditAction =
    AuditAction::new("auth.service_account_secret.rotated");

/// A service account's secret was revoked. Actor: the caller; subject: the
/// service account. Details: `secret_id`.
pub const SERVICE_ACCOUNT_SECRET_REVOKED: AuditAction =
    AuditAction::new("auth.service_account_secret.revoked");

/// An upstream provider was added. Actor: the caller. Details:
/// `provider_id`, `enabled`.
pub const UPSTREAM_PROVIDER_CREATED: AuditAction =
    AuditAction::new("auth.upstream_provider.created");

/// An upstream provider's settings changed. Actor: the caller. Details:
/// `provider_id`, `enabled`, `client_secret_changed`.
pub const UPSTREAM_PROVIDER_UPDATED: AuditAction =
    AuditAction::new("auth.upstream_provider.updated");

/// An upstream provider was deleted. Actor: the caller. Details:
/// `provider_id`.
pub const UPSTREAM_PROVIDER_DELETED: AuditAction =
    AuditAction::new("auth.upstream_provider.deleted");

/// An invited member was issued an enrolment link. Actor: the caller;
/// subject: the member. Details: `expires_at_unix_ms`.
pub const ENROLMENT_LINK_ISSUED: AuditAction = AuditAction::new("auth.enrolment_link.issued");
