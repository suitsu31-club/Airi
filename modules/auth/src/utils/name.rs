//! The name rule of credentials their holder labels: service-account
//! secrets and passkeys.
//!
//! [`VALID_CREDENTIAL_NAME`] proves it; services take the proven value
//! (`Proven<String, ValidCredentialName>`).

use std::convert::Infallible;
use wakuwaku::proof::{DeniedReason, PureVerifier, ValidateError};

/// The name breaks [`is_credential_name`].
pub static INVALID_CREDENTIAL_NAME: DeniedReason =
    DeniedReason("must be 1-64 characters, without surrounding spaces or control characters");

/// A credential's name: 1–64 characters, no leading or trailing whitespace,
/// no control characters.
pub fn is_credential_name(text: &str) -> bool {
    (1..=64).contains(&text.chars().count())
        && text.trim() == text
        && !text.chars().any(char::is_control)
}

/// Evidence that a string is a credential name ([`is_credential_name`]).
#[derive(Debug)]
pub struct ValidCredentialName(());

fn check_credential_name(text: &str) -> Result<ValidCredentialName, ValidateError<Infallible>> {
    if is_credential_name(text) {
        Ok(ValidCredentialName(()))
    } else {
        Err(ValidateError::Deny(INVALID_CREDENTIAL_NAME))
    }
}

/// The check for credential names.
pub static VALID_CREDENTIAL_NAME: PureVerifier<String, ValidCredentialName, str> =
    PureVerifier::new(check_credential_name);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credential_names() {
        for ok in ["ci", "deploy key", &"n".repeat(64), &"鍵".repeat(64)] {
            assert!(is_credential_name(ok), "{ok:?}");
        }
        for bad in ["", &"n".repeat(65), " ci", "ci ", "c\ni", "c\u{7f}i"] {
            assert!(!is_credential_name(bad), "{bad:?}");
        }
    }
}
