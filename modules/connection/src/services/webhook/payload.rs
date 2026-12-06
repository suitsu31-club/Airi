//! What a webhook delivers: the versioned JSON envelope, and the `data` of
//! each event type, built from `membership`'s events.
//!
//! Every time is RFC 3339 in UTC, or `null` when the event leaves it open.
//! Subjects are `{"type": "member" | "service_account", "id": …}`; grant
//! holders are `{"type": "subject", "subject": …}`,
//! `{"type": "group", "group_id": …}` or
//! `{"type": "group_subject", "group_id": …, "subject": …}`.

use base::Error;
use membership::events::grant::{GrantAdded, GrantChanged, GrantHolder, GrantRemoved};
use membership::events::group::{GroupMemberAdded, GroupMemberRemoved, GroupMembershipChanged};
use membership::events::member::{
    MemberActivated, MemberCreated, MemberDeleted, MemberPurged, MemberReinstated, MemberRestored,
    MemberSuspended, MemberUpdated,
};
use membership::events::{EventSubject, RemovalReason};
use serde_json::{Value, json};
use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, PrimitiveDateTime};
use uuid::Uuid;

/// The version of the envelope and of every `data` shape.
const PAYLOAD_VERSION: u32 = 1;

/// An event a webhook endpoint can subscribe to.
pub trait WebhookPayload {
    /// The `type` of the envelope, e.g. `member.created`.
    const TYPE: &'static str;

    /// The `data` of the envelope.
    fn data(&self) -> Value;
}

/// Every event type an endpoint can subscribe to, in a stable order.
pub const EVENT_TYPES: &[&str] = &[
    <MemberCreated as WebhookPayload>::TYPE,
    <MemberActivated as WebhookPayload>::TYPE,
    <MemberUpdated as WebhookPayload>::TYPE,
    <MemberSuspended as WebhookPayload>::TYPE,
    <MemberReinstated as WebhookPayload>::TYPE,
    <MemberDeleted as WebhookPayload>::TYPE,
    <MemberRestored as WebhookPayload>::TYPE,
    <MemberPurged as WebhookPayload>::TYPE,
    <GroupMemberAdded as WebhookPayload>::TYPE,
    <GroupMembershipChanged as WebhookPayload>::TYPE,
    <GroupMemberRemoved as WebhookPayload>::TYPE,
    <GrantAdded as WebhookPayload>::TYPE,
    <GrantChanged as WebhookPayload>::TYPE,
    <GrantRemoved as WebhookPayload>::TYPE,
];

/// The type of a test delivery; it can't be subscribed to. Its `data` is
/// `{"endpoint_id": …}`.
pub const TEST_EVENT_TYPE: &str = "webhook.test";

/// The body of event `event_id` of type `event_type`, handled at `at`:
/// `{"version": 1, "id": …, "type": …, "timestamp": …, "data": …}`.
pub fn envelope(event_id: Uuid, event_type: &str, at: PrimitiveDateTime, data: Value) -> String {
    json!({
        "version": PAYLOAD_VERSION,
        "id": event_id,
        "type": event_type,
        "timestamp": rfc3339(at.assume_utc()),
        "data": data,
    })
    .to_string()
}

/// `given` as the event types an endpoint subscribes to: each once, in
/// [`EVENT_TYPES`] order. `InvalidInput` when it is empty or names a type
/// that isn't in [`EVENT_TYPES`].
pub fn event_types(given: Vec<String>) -> Result<Vec<String>, Error> {
    if given.is_empty()
        || given
            .iter()
            .any(|name| !EVENT_TYPES.contains(&name.as_str()))
    {
        return Err(Error::InvalidInput);
    }
    Ok(EVENT_TYPES
        .iter()
        .filter(|known| given.iter().any(|name| name == *known))
        .map(|known| (*known).to_owned())
        .collect())
}

fn rfc3339(at: OffsetDateTime) -> Value {
    at.format(&Rfc3339).map_or(Value::Null, Value::String)
}

/// Unix milliseconds as RFC 3339; `null` out of range.
fn time_ms(ms: i64) -> Value {
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms).saturating_mul(1_000_000))
        .map_or(Value::Null, rfc3339)
}

fn open_time_ms(ms: Option<i64>) -> Value {
    ms.map_or(Value::Null, time_ms)
}

fn subject(subject: &EventSubject) -> Value {
    match subject {
        EventSubject::Member(id) => json!({ "type": "member", "id": id }),
        EventSubject::ServiceAccount(id) => json!({ "type": "service_account", "id": id }),
    }
}

fn holder(holder: &GrantHolder) -> Value {
    match holder {
        GrantHolder::Subject(held_by) => json!({ "type": "subject", "subject": subject(held_by) }),
        GrantHolder::Group(group_id) => json!({ "type": "group", "group_id": group_id }),
        GrantHolder::GroupSubject {
            group,
            subject: held_by,
        } => json!({
            "type": "group_subject",
            "group_id": group,
            "subject": subject(held_by),
        }),
    }
}

const fn reason(reason: RemovalReason) -> &'static str {
    match reason {
        RemovalReason::Revoked => "revoked",
        RemovalReason::Expired => "expired",
        RemovalReason::RoleDeleted => "role_deleted",
        RemovalReason::Removed => "removed",
    }
}

/// A member event whose `data` is `{"member_id": …}`.
macro_rules! member_payload {
    ($($event:ty => $type:literal),+ $(,)?) => {
        $(
            impl WebhookPayload for $event {
                const TYPE: &'static str = $type;

                fn data(&self) -> Value {
                    json!({ "member_id": self.member_id })
                }
            }
        )+
    };
}

member_payload! {
    MemberActivated => "member.activated",
    MemberUpdated => "member.updated",
    MemberSuspended => "member.suspended",
    MemberReinstated => "member.reinstated",
    MemberRestored => "member.restored",
    MemberPurged => "member.purged",
}

impl WebhookPayload for MemberCreated {
    const TYPE: &'static str = "member.created";

    fn data(&self) -> Value {
        json!({ "member_id": self.member_id, "invited": self.invited })
    }
}

impl WebhookPayload for MemberDeleted {
    const TYPE: &'static str = "member.deleted";

    fn data(&self) -> Value {
        json!({
            "member_id": self.member_id,
            "purge_after": time_ms(self.purge_after_unix_ms),
        })
    }
}

impl WebhookPayload for GroupMemberAdded {
    const TYPE: &'static str = "group_member.added";

    fn data(&self) -> Value {
        json!({
            "group_id": self.group_id,
            "subject": subject(&self.subject),
            "valid_from": open_time_ms(self.valid_from_ms),
            "valid_until": open_time_ms(self.valid_until_ms),
        })
    }
}

impl WebhookPayload for GroupMembershipChanged {
    const TYPE: &'static str = "group_member.changed";

    fn data(&self) -> Value {
        json!({
            "group_id": self.group_id,
            "subject": subject(&self.subject),
            "valid_from": open_time_ms(self.valid_from_ms),
            "valid_until": open_time_ms(self.valid_until_ms),
        })
    }
}

impl WebhookPayload for GroupMemberRemoved {
    const TYPE: &'static str = "group_member.removed";

    fn data(&self) -> Value {
        json!({
            "group_id": self.group_id,
            "subject": subject(&self.subject),
            "reason": reason(self.reason),
        })
    }
}

impl WebhookPayload for GrantAdded {
    const TYPE: &'static str = "grant.added";

    fn data(&self) -> Value {
        json!({
            "grant_id": self.grant_id,
            "role_id": self.role_id,
            "holder": holder(&self.holder),
            "valid_from": open_time_ms(self.valid_from_ms),
            "valid_until": open_time_ms(self.valid_until_ms),
        })
    }
}

impl WebhookPayload for GrantChanged {
    const TYPE: &'static str = "grant.changed";

    fn data(&self) -> Value {
        json!({
            "grant_id": self.grant_id,
            "role_id": self.role_id,
            "holder": holder(&self.holder),
            "valid_from": open_time_ms(self.valid_from_ms),
            "valid_until": open_time_ms(self.valid_until_ms),
        })
    }
}

impl WebhookPayload for GrantRemoved {
    const TYPE: &'static str = "grant.removed";

    fn data(&self) -> Value {
        json!({
            "grant_id": self.grant_id,
            "role_id": self.role_id,
            "holder": holder(&self.holder),
            "reason": reason(self.reason),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn envelope_is_versioned_and_stamped_in_utc() {
        let id = Uuid::now_v7();
        let body = envelope(
            id,
            "member.created",
            datetime!(2026-12-05 06:02:50.5),
            json!({ "member_id": id }),
        );
        let value: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(value["version"], 1);
        assert_eq!(value["id"], id.to_string());
        assert_eq!(value["type"], "member.created");
        assert_eq!(value["timestamp"], "2026-12-05T06:02:50.5Z");
        assert_eq!(value["data"]["member_id"], id.to_string());
    }

    #[test]
    fn member_deleted_carries_purge_after() {
        let event = MemberDeleted {
            member_id: Uuid::nil(),
            purge_after_unix_ms: 1_000,
        };
        assert_eq!(event.data()["purge_after"], "1970-01-01T00:00:01Z");
    }

    #[test]
    fn group_member_removed_names_the_subject_and_reason() {
        let member = Uuid::now_v7();
        let event = GroupMemberRemoved {
            group_id: Uuid::nil(),
            subject: EventSubject::Member(member),
            reason: RemovalReason::Expired,
        };
        let data = event.data();
        assert_eq!(
            data["subject"],
            json!({ "type": "member", "id": member.to_string() })
        );
        assert_eq!(data["reason"], "expired");
    }

    #[test]
    fn grant_added_to_a_group_member_names_both() {
        let group = Uuid::now_v7();
        let event = GrantAdded {
            grant_id: Uuid::nil(),
            role_id: Uuid::nil(),
            holder: GrantHolder::GroupSubject {
                group,
                subject: EventSubject::ServiceAccount(Uuid::nil()),
            },
            valid_from_ms: None,
            valid_until_ms: Some(0),
        };
        let data = event.data();
        assert_eq!(data["holder"]["type"], "group_subject");
        assert_eq!(data["holder"]["group_id"], group.to_string());
        assert_eq!(data["holder"]["subject"]["type"], "service_account");
        assert_eq!(data["valid_from"], Value::Null);
        assert_eq!(data["valid_until"], "1970-01-01T00:00:00Z");
    }

    #[test]
    fn event_types_are_checked_and_deduplicated() {
        let names = |list: &[&str]| list.iter().map(|name| (*name).to_owned()).collect();
        assert!(event_types(names(&[])).is_err());
        assert!(event_types(names(&[TEST_EVENT_TYPE])).is_err());
        assert!(event_types(names(&["nope"])).is_err());
        assert_eq!(
            event_types(names(&["grant.added", "member.created", "grant.added"])).unwrap(),
            ["member.created", "grant.added"],
        );
    }

    #[test]
    fn event_types_are_unique() {
        let mut sorted = EVENT_TYPES.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), EVENT_TYPES.len());
    }
}
