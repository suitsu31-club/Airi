//! The name rule of service-account secrets.
//!
//! [`VALID_SECRET_NAME`] proves it; services take the proven value
//! (`Proven<String, ValidSecretName>`).

use std::convert::Infallible;
use wakuwaku::proof::{DeniedReason, PureVerifier, ValidateError};

/// The name breaks [`is_secret_name`].
pub static INVALID_SECRET_NAME: DeniedReason =
    DeniedReason("must be 1-64 characters, without surrounding spaces or control characters");

/// A secret's name: 1–64 characters, no leading or trailing whitespace, no
/// control characters.
pub fn is_secret_name(text: &str) -> bool {
    (1..=64).contains(&text.chars().count())
        && text.trim() == text
        && !text.chars().any(char::is_control)
}

/// Evidence that a string is a secret name ([`is_secret_name`]).
#[derive(Debug)]
pub struct ValidSecretName(());

fn check_secret_name(text: &str) -> Result<ValidSecretName, ValidateError<Infallible>> {
    if is_secret_name(text) {
        Ok(ValidSecretName(()))
    } else {
        Err(ValidateError::Deny(INVALID_SECRET_NAME))
    }
}

/// The check for secret names.
pub static VALID_SECRET_NAME: PureVerifier<String, ValidSecretName, str> =
    PureVerifier::new(check_secret_name);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_names() {
        for ok in ["ci", "deploy key", &"n".repeat(64), &"鍵".repeat(64)] {
            assert!(is_secret_name(ok), "{ok:?}");
        }
        for bad in ["", &"n".repeat(65), " ci", "ci ", "c\ni", "c\u{7f}i"] {
            assert!(!is_secret_name(bad), "{bad:?}");
        }
    }
}
