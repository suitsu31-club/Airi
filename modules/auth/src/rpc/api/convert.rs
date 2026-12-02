//! Conversions from the domain types of the services to the wire types of
//! `app.auth.api`.

use crate::services::session::SessionView;
use app_protobuf::auth::api as pb;
use base::rpc::convert::timestamp;
use rebac::AuthMethod;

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

/// A count as the wire carries it, saturated.
pub(crate) fn count(count: u64) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}
