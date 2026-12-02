//! The stored names of [`AuthMethod`]s (`auth.session.auth_methods`).

use rebac::AuthMethod;

/// The name `method` is stored as.
pub const fn name(method: AuthMethod) -> &'static str {
    match method {
        AuthMethod::Password => "password",
        AuthMethod::Totp => "totp",
        AuthMethod::RecoveryCode => "recovery_code",
        AuthMethod::Passkey => "passkey",
        AuthMethod::EmailCode => "email_code",
        AuthMethod::MagicLink => "magic_link",
        AuthMethod::Upstream => "upstream",
        AuthMethod::ServiceSecret => "service_secret",
    }
}

/// The method stored as `name`; `None` for an unknown name.
pub fn from_name(name: &str) -> Option<AuthMethod> {
    Some(match name {
        "password" => AuthMethod::Password,
        "totp" => AuthMethod::Totp,
        "recovery_code" => AuthMethod::RecoveryCode,
        "passkey" => AuthMethod::Passkey,
        "email_code" => AuthMethod::EmailCode,
        "magic_link" => AuthMethod::MagicLink,
        "upstream" => AuthMethod::Upstream,
        "service_secret" => AuthMethod::ServiceSecret,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_method_round_trips_through_its_name() {
        for method in [
            AuthMethod::Password,
            AuthMethod::Totp,
            AuthMethod::RecoveryCode,
            AuthMethod::Passkey,
            AuthMethod::EmailCode,
            AuthMethod::MagicLink,
            AuthMethod::Upstream,
            AuthMethod::ServiceSecret,
        ] {
            assert_eq!(from_name(name(method)), Some(method));
        }
        assert_eq!(from_name("sms"), None);
    }
}
