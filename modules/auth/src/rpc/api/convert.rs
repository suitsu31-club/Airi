//! Conversions between the wire types of `app.auth.api` and the domain
//! types of the services. Every malformed value is [`Error::InvalidInput`].

use crate::entities::db::upstream_provider::UpstreamKind;
use crate::services::passkey::PasskeyView;
use crate::services::secret::SecretView;
use crate::services::session::SessionView;
use crate::services::upstream::IdentityView;
use crate::services::upstream::provider::ProviderView;
use app_protobuf::auth::api as pb;
use base::Error;
use base::rpc::convert::timestamp;
use membership::entities::db::member::MemberId;
use membership::services::access::MemberObject;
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
