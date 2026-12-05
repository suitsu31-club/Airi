//! Authentication methods: the stored names of [`AuthMethod`]s
//! (`auth.session.auth_methods`), and the methods a person signs in with
//! ([`SignInMethod`]) with the factors they count for.

use rebac::AuthMethod;
use serde::{Deserialize, Serialize};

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

/// A way a person proves who they are in the sign-in flow: every
/// [`AuthMethod`] but the service-account secret. Serialized as its stored
/// [`name`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignInMethod {
    Password,
    Totp,
    RecoveryCode,
    Passkey,
    EmailCode,
    MagicLink,
    Upstream,
}

impl SignInMethod {
    pub const ALL: [Self; 7] = [
        Self::Passkey,
        Self::Password,
        Self::EmailCode,
        Self::MagicLink,
        Self::Upstream,
        Self::Totp,
        Self::RecoveryCode,
    ];

    pub const fn auth_method(self) -> AuthMethod {
        match self {
            Self::Password => AuthMethod::Password,
            Self::Totp => AuthMethod::Totp,
            Self::RecoveryCode => AuthMethod::RecoveryCode,
            Self::Passkey => AuthMethod::Passkey,
            Self::EmailCode => AuthMethod::EmailCode,
            Self::MagicLink => AuthMethod::MagicLink,
            Self::Upstream => AuthMethod::Upstream,
        }
    }

    /// `None` for [`AuthMethod::ServiceSecret`]: no person signs in with it.
    pub const fn from_auth_method(method: AuthMethod) -> Option<Self> {
        Some(match method {
            AuthMethod::Password => Self::Password,
            AuthMethod::Totp => Self::Totp,
            AuthMethod::RecoveryCode => Self::RecoveryCode,
            AuthMethod::Passkey => Self::Passkey,
            AuthMethod::EmailCode => Self::EmailCode,
            AuthMethod::MagicLink => Self::MagicLink,
            AuthMethod::Upstream => Self::Upstream,
            AuthMethod::ServiceSecret => return None,
        })
    }

    /// Whether it only counts on top of another method: a six-digit code or
    /// a recovery code alone never signs anyone in.
    pub const fn second_factor_only(self) -> bool {
        matches!(self, Self::Totp | Self::RecoveryCode)
    }

    /// Whether it is two factors by itself: a passkey is a device its
    /// holder unlocks, so #25 must ask for user verification.
    pub const fn multi_factor(self) -> bool {
        matches!(self, Self::Passkey)
    }

    /// Whether it can be an invited member's first credential.
    pub const fn enrols(self) -> bool {
        matches!(self, Self::Passkey | Self::Password | Self::Upstream)
    }
}

/// Whether `methods` amount to a second factor: a passkey, or a method that
/// can begin a sign-in together with a TOTP or recovery code.
pub fn second_factor_satisfied(methods: &[SignInMethod]) -> bool {
    methods.iter().any(|method| method.multi_factor())
        || (methods.iter().any(|method| !method.second_factor_only())
            && methods.iter().any(|method| method.second_factor_only()))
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

    #[test]
    fn a_sign_in_method_is_serialized_as_its_stored_name() {
        for method in SignInMethod::ALL {
            let stored = name(method.auth_method());
            assert_eq!(
                serde_json::to_value(method).unwrap(),
                serde_json::Value::from(stored)
            );
            assert_eq!(
                from_name(stored).and_then(SignInMethod::from_auth_method),
                Some(method)
            );
        }
        assert_eq!(
            SignInMethod::from_auth_method(AuthMethod::ServiceSecret),
            None
        );
    }

    #[test]
    fn a_second_factor_is_a_passkey_or_a_code_on_top_of_another_method() {
        use SignInMethod::{EmailCode, Passkey, Password, RecoveryCode, Totp, Upstream};

        for methods in [
            &[Passkey][..],
            &[Password, Totp],
            &[Upstream, RecoveryCode],
            &[Password, Passkey],
        ] {
            assert!(second_factor_satisfied(methods), "{methods:?}");
        }
        for methods in [
            &[][..],
            &[Password],
            &[Password, EmailCode],
            &[Totp, RecoveryCode],
        ] {
            assert!(!second_factor_satisfied(methods), "{methods:?}");
        }
    }
}
