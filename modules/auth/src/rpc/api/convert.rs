//! Conversions between the wire types of `app.auth.api` and the domain
//! types of the services. Every malformed value is [`Error::InvalidInput`].

use crate::config::{PolicyConfig, SessionConfig};
use crate::entities::db::upstream_provider::UpstreamKind;
use crate::services::passkey::PasskeyView;
use crate::services::secret::SecretView;
use crate::services::session::SessionView;
use crate::services::settings::SignInSettings;
use crate::services::upstream::IdentityView;
use crate::services::upstream::provider::ProviderView;
use crate::utils::method::SignInMethod;
use app_protobuf::auth::api as pb;
use app_protobuf::membership::api as mpb;
use base::Error;
use base::entities::db::audit_record::AuditRecordEntity;
use base::rpc::convert::{timestamp, uuid};
use membership::entities::db::member::MemberId;
use membership::services::access::MemberObject;
use membership::services::page::{Page, PageRequest};
use rebac::{AuthMethod, Caller, Subject};
use wakuwaku::proof::{Proven, PureVerifier, ValidateError};

/// The calling member, for the services on the caller's own credentials;
/// `InvalidInput` for a service account, which has none of them.
pub(crate) fn own(caller: &Caller) -> Result<MemberObject, Error> {
    match caller.subject() {
        Subject::Member(id) => Ok(MemberObject(MemberId(id))),
        Subject::ServiceAccount(_) => Err(Error::InvalidInput),
    }
}

/// `value` proven by `verifier`; a denial is `InvalidInput`.
pub(crate) fn verified<P>(
    verifier: &PureVerifier<String, P, str>,
    value: String,
) -> Result<Proven<String, P>, Error> {
    verifier.prove(value).map_err(|error| match error {
        ValidateError::Deny(_) => Error::InvalidInput,
        ValidateError::IoError(never) => match never {},
    })
}

/// The wire form of an authentication method.
pub(crate) const fn auth_method_proto(method: AuthMethod) -> pb::AuthMethod {
    match method {
        AuthMethod::Password => pb::AuthMethod::Password,
        AuthMethod::Totp => pb::AuthMethod::Totp,
        AuthMethod::RecoveryCode => pb::AuthMethod::RecoveryCode,
        AuthMethod::Passkey => pb::AuthMethod::Passkey,
        AuthMethod::EmailCode => pb::AuthMethod::EmailCode,
        AuthMethod::MagicLink => pb::AuthMethod::MagicLink,
        AuthMethod::Upstream => pb::AuthMethod::Upstream,
        AuthMethod::ServiceSecret => pb::AuthMethod::ServiceSecret,
    }
}

/// The wire form of a session; `current` if the call was made with it.
pub(crate) fn session(session: SessionView, current: bool) -> pb::Session {
    pb::Session {
        id: session.id.to_string(),
        member_id: session.member.0.to_string(),
        created_at: Some(timestamp(session.created_at)),
        last_seen_at: Some(timestamp(session.last_seen_at)),
        expires_at: Some(timestamp(session.expires_at)),
        authenticated_at: Some(timestamp(session.authenticated_at)),
        auth_methods: session
            .methods
            .into_iter()
            .map(|method| auth_method_proto(method).into())
            .collect(),
        ip: session.ip.map(|ip| ip.to_string()),
        user_agent: session.user_agent,
        current,
    }
}

/// The wire form of a service-account secret, without its value.
pub(crate) fn secret(secret: SecretView) -> pb::ServiceAccountSecret {
    pb::ServiceAccountSecret {
        id: secret.id.to_string(),
        service_account_id: secret.service_account.0.to_string(),
        name: secret.name,
        created_at: Some(timestamp(secret.created_at)),
        expires_at: secret.expires_at.map(timestamp),
        last_used_at: secret.last_used_at.map(timestamp),
    }
}

/// The wire form of a passkey, without its key.
pub(crate) fn passkey(passkey: PasskeyView) -> pb::Passkey {
    pb::Passkey {
        id: passkey.id.to_string(),
        name: passkey.name,
        created_at: Some(timestamp(passkey.created_at)),
        last_used_at: passkey.last_used_at.map(timestamp),
        backup_eligible: passkey.backup_eligible,
        backed_up: passkey.backup_state,
    }
}

/// The wire form of a provider's kind.
pub(crate) const fn upstream_kind_proto(kind: UpstreamKind) -> pb::UpstreamProviderKind {
    match kind {
        UpstreamKind::Oidc => pb::UpstreamProviderKind::Oidc,
        UpstreamKind::Google => pb::UpstreamProviderKind::Google,
        UpstreamKind::Github => pb::UpstreamProviderKind::Github,
        UpstreamKind::Discord => pb::UpstreamProviderKind::Discord,
    }
}

/// The wire form of an upstream provider, without its client secret.
pub(crate) fn upstream_provider(provider: ProviderView) -> pb::UpstreamProvider {
    pb::UpstreamProvider {
        id: provider.id.0.to_string(),
        kind: upstream_kind_proto(provider.kind).into(),
        display_name: provider.display_name,
        issuer: provider.issuer,
        client_id: provider.client_id,
        link_by_verified_email: provider.link_by_verified_email,
        enabled: provider.enabled,
        created_at: Some(timestamp(provider.created_at)),
        updated_at: Some(timestamp(provider.updated_at)),
    }
}

/// The wire form of a linked upstream account.
pub(crate) fn upstream_identity(identity: IdentityView) -> pb::UpstreamIdentity {
    pb::UpstreamIdentity {
        id: identity.id.to_string(),
        provider_id: identity.provider_id.0.to_string(),
        provider_kind: upstream_kind_proto(identity.provider_kind).into(),
        provider_display_name: identity.provider_display_name,
        label: identity.label,
        created_at: Some(timestamp(identity.created_at)),
        last_used_at: identity.last_used_at.map(timestamp),
    }
}

/// A count as the wire carries it, saturated.
pub(crate) fn count(count: u64) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// The page a request asks for; an unset page is the first page of the
/// default size, an empty token the first page.
pub(crate) fn page(page: Option<&mpb::PageRequest>) -> Result<PageRequest, Error> {
    let Some(page) = page else {
        return Ok(PageRequest::default());
    };
    let after = match page.page_token.as_str() {
        "" => None,
        token => Some(uuid(token)?),
    };
    Ok(PageRequest {
        size: page.page_size,
        after,
    })
}

/// The `next_page_token` of a page: the next `after`, or `""` on the last
/// page.
pub(crate) fn next_page_token<T>(page: &Page<T>) -> String {
    page.next.map(|id| id.to_string()).unwrap_or_default()
}

/// The wire form of a subject.
fn subject_proto(subject: Subject) -> mpb::Subject {
    let kind = match subject {
        Subject::Member(id) => mpb::subject::Kind::MemberId(id.to_string()),
        Subject::ServiceAccount(id) => mpb::subject::Kind::ServiceAccountId(id.to_string()),
    };
    mpb::Subject { kind: Some(kind) }
}

/// The wire form of a JSON value.
fn json_value(value: serde_json::Value) -> prost_types::Value {
    use prost_types::value::Kind;
    use serde_json::Value;
    let kind = match value {
        Value::Null => Kind::NullValue(prost_types::NullValue::NullValue.into()),
        Value::Bool(value) => Kind::BoolValue(value),
        Value::Number(number) => number.as_f64().map_or(
            Kind::NullValue(prost_types::NullValue::NullValue.into()),
            Kind::NumberValue,
        ),
        Value::String(value) => Kind::StringValue(value),
        Value::Array(values) => Kind::ListValue(prost_types::ListValue {
            values: values.into_iter().map(json_value).collect(),
        }),
        Value::Object(fields) => Kind::StructValue(json_struct(fields)),
    };
    prost_types::Value { kind: Some(kind) }
}

fn json_struct(fields: serde_json::Map<String, serde_json::Value>) -> prost_types::Struct {
    prost_types::Struct {
        fields: fields
            .into_iter()
            .map(|(key, value)| (key, json_value(value)))
            .collect(),
    }
}

/// The wire form of an audit record. Its details are a JSON object; any
/// other value would be stored nowhere, and shows as no field.
pub(crate) fn audit_record(record: AuditRecordEntity) -> pb::AuditRecord {
    let details = match record.details {
        serde_json::Value::Object(fields) => json_struct(fields),
        _ => prost_types::Struct::default(),
    };
    pb::AuditRecord {
        id: record.id.to_string(),
        occurred_at: Some(timestamp(record.occurred_at)),
        action: record.action,
        actor: record.actor.map(subject_proto),
        credential_id: record.credential_id.map(|id| id.to_string()),
        subject: record.subject.map(subject_proto),
        flow_id: record.flow_id.map(|id| id.to_string()),
        ip: record.ip.map(|ip| ip.to_string()),
        user_agent: record.user_agent,
        details: Some(details),
    }
}

/// The sign-in method of the wire `method`; UNSPECIFIED, SERVICE_SECRET
/// and unknown values are `InvalidInput`.
pub(crate) fn sign_in_method(method: i32) -> Result<SignInMethod, Error> {
    let method = match pb::AuthMethod::try_from(method).map_err(|_| Error::InvalidInput)? {
        pb::AuthMethod::Unspecified | pb::AuthMethod::ServiceSecret => {
            return Err(Error::InvalidInput);
        }
        pb::AuthMethod::Password => AuthMethod::Password,
        pb::AuthMethod::Totp => AuthMethod::Totp,
        pb::AuthMethod::RecoveryCode => AuthMethod::RecoveryCode,
        pb::AuthMethod::Passkey => AuthMethod::Passkey,
        pb::AuthMethod::EmailCode => AuthMethod::EmailCode,
        pb::AuthMethod::MagicLink => AuthMethod::MagicLink,
        pb::AuthMethod::Upstream => AuthMethod::Upstream,
    };
    SignInMethod::from_auth_method(method).ok_or(Error::InvalidInput)
}

/// The sign-in policy of the wire `policy`; a missing one is
/// `InvalidInput`.
pub(crate) fn sign_in_policy(policy: Option<pb::SignInPolicy>) -> Result<PolicyConfig, Error> {
    let policy = policy.ok_or(Error::InvalidInput)?;
    Ok(PolicyConfig {
        permit_root_sign_in: policy.permit_root_sign_in,
        methods: policy
            .methods
            .into_iter()
            .map(sign_in_method)
            .collect::<Result<_, _>>()?,
        require_second_factor: policy.require_second_factor,
        second_factor_roles: policy
            .second_factor_role_ids
            .iter()
            .map(|id| uuid(id))
            .collect::<Result<_, _>>()?,
    })
}

/// The session lifetimes of the wire `session`; a missing one is
/// `InvalidInput`.
pub(crate) fn session_lifetimes(
    session: Option<pb::SessionLifetimes>,
) -> Result<SessionConfig, Error> {
    let session = session.ok_or(Error::InvalidInput)?;
    Ok(SessionConfig {
        idle_lifetime_secs: session.idle_lifetime_secs.into(),
        absolute_lifetime_secs: session.absolute_lifetime_secs.into(),
    })
}

/// The wire form of the sign-in settings; a lifetime past `u32` shows as
/// `u32::MAX`.
pub(crate) fn sign_in_settings(settings: SignInSettings) -> pb::SignInSettings {
    let secs = |secs: u64| u32::try_from(secs).unwrap_or(u32::MAX);
    pb::SignInSettings {
        policy: Some(pb::SignInPolicy {
            permit_root_sign_in: settings.policy.permit_root_sign_in,
            methods: settings
                .policy
                .methods
                .into_iter()
                .map(|method| auth_method_proto(method.auth_method()).into())
                .collect(),
            require_second_factor: settings.policy.require_second_factor,
            second_factor_role_ids: settings
                .policy
                .second_factor_roles
                .iter()
                .map(ToString::to_string)
                .collect(),
        }),
        session: Some(pb::SessionLifetimes {
            idle_lifetime_secs: secs(settings.session.idle_lifetime_secs),
            absolute_lifetime_secs: secs(settings.session.absolute_lifetime_secs),
        }),
        upstream_redirect_uri: settings.upstream_redirect_uri,
    }
}
