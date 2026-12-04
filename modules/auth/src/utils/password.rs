//! Passwords: the rule a new one follows ([`check_rule`]), and Argon2id
//! hashes stored as PHC strings.
//!
//! A password is NFKC-normalized before it is hashed or checked, so the
//! same characters typed on different keyboards (composed or decomposed,
//! full or half width) are the same password.
//!
//! Hashing takes tens of milliseconds of CPU by design: call these on a
//! blocking thread.

use crate::config::PasswordConfig;
use argon2::password_hash::Error as HashError;
use argon2::{
    ARGON2ID_IDENT, Algorithm, Argon2, Params, PasswordHash, PasswordHasher, PasswordVerifier,
    Version,
};
use unicode_normalization::UnicodeNormalization;

/// The most characters a password may have.
pub const MAX_CHARS: usize = 256;

/// Why a new password is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RuleError {
    /// Fewer characters than `@auth/password` `min_length`, which it holds.
    #[error("the password must have at least {0} characters")]
    TooShort(usize),
    #[error("the password must have at most {MAX_CHARS} characters")]
    TooLong,
}

/// Whether `password` may be set under `config`: between `min_length` and
/// [`MAX_CHARS`] characters, counted after normalization.
pub fn check_rule(password: &str, config: &PasswordConfig) -> Result<(), RuleError> {
    let min = usize::try_from(config.min_length).map_or(MAX_CHARS, |min| min.min(MAX_CHARS));
    let chars = password.nfkc().count();
    if chars > MAX_CHARS {
        Err(RuleError::TooLong)
    } else if chars < min {
        Err(RuleError::TooShort(min))
    } else {
        Ok(())
    }
}

/// The Argon2 parameters `config` names; an error for ones Argon2 refuses.
pub fn params(config: &PasswordConfig) -> Result<Params, argon2::Error> {
    Params::new(
        config.memory_kib,
        config.iterations,
        config.parallelism,
        None,
    )
}

fn normalized(password: &str) -> String {
    password.nfkc().collect()
}

/// The PHC string of `password` hashed with Argon2id under `params`, with a
/// fresh salt.
pub fn hash(password: &str, params: Params) -> Result<String, HashError> {
    let hash = Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password(normalized(password).as_bytes())?;
    Ok(hash.to_string())
}

/// Whether `password` is the one `stored` (a PHC string) was made from.
/// An error when `stored` is no Argon2 hash.
pub fn verify(password: &str, stored: &str) -> Result<bool, HashError> {
    // The hash names its own algorithm, version and parameters.
    match Argon2::default().verify_password(normalized(password).as_bytes(), stored) {
        Ok(()) => Ok(true),
        Err(HashError::PasswordInvalid) => Ok(false),
        Err(error) => Err(error),
    }
}

/// Whether `stored` should be rewritten to be an Argon2id hash under
/// `params`: it is another algorithm or version, has other costs, or can't
/// be read.
pub fn needs_rehash(stored: &str, params: &Params) -> bool {
    let Ok(hash) = PasswordHash::new(stored) else {
        return true;
    };
    let Ok(current) = Params::try_from(&hash) else {
        return true;
    };
    hash.algorithm != ARGON2ID_IDENT
        || hash.version != Some(Version::V0x13.into())
        || current.m_cost() != params.m_cost()
        || current.t_cost() != params.t_cost()
        || current.p_cost() != params.p_cost()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cheap parameters: the tests check the format, not the cost.
    fn cheap() -> Params {
        Params::new(64, 1, 1, None).unwrap()
    }

    #[test]
    fn the_length_rule_counts_normalized_characters() {
        let config = PasswordConfig {
            min_length: 4,
            ..PasswordConfig::default()
        };
        assert_eq!(check_rule("abc", &config), Err(RuleError::TooShort(4)));
        assert_eq!(check_rule("abcd", &config), Ok(()));
        // Four characters, not twelve bytes.
        assert_eq!(check_rule("パスワ\u{30fc}", &config), Ok(()));
        // "e" and a combining acute accent compose into one character:
        // four code points, three characters.
        assert_eq!(
            check_rule("ae\u{301}b", &config),
            Err(RuleError::TooShort(4))
        );
        assert_eq!(check_rule(&"a".repeat(MAX_CHARS), &config), Ok(()));
        assert_eq!(
            check_rule(&"a".repeat(MAX_CHARS + 1), &config),
            Err(RuleError::TooLong)
        );
        // A minimum past the maximum can't lock every password out.
        let config = PasswordConfig {
            min_length: u32::MAX,
            ..PasswordConfig::default()
        };
        assert_eq!(check_rule(&"a".repeat(MAX_CHARS), &config), Ok(()));
    }

    #[test]
    fn a_hash_verifies_its_password_however_it_is_composed() {
        let stored = hash("caf\u{e9} au lait", cheap()).unwrap();
        assert!(stored.starts_with("$argon2id$v=19$m=64,t=1,p=1$"));
        assert!(verify("caf\u{e9} au lait", &stored).unwrap());
        assert!(verify("cafe\u{301} au lait", &stored).unwrap());
        assert!(!verify("cafe au lait", &stored).unwrap());
        // A fresh salt every time.
        assert_ne!(stored, hash("caf\u{e9} au lait", cheap()).unwrap());
        assert!(verify("anything", "not a hash").is_err());
    }

    #[test]
    fn a_hash_is_rewritten_when_its_parameters_change() {
        let stored = hash("correct horse", cheap()).unwrap();
        assert!(!needs_rehash(&stored, &cheap()));
        for other in [
            Params::new(128, 1, 1, None).unwrap(),
            Params::new(64, 2, 1, None).unwrap(),
            Params::new(64, 1, 2, None).unwrap(),
        ] {
            assert!(needs_rehash(&stored, &other));
        }
        let argon2i = Argon2::new(Algorithm::Argon2i, Version::V0x13, cheap())
            .hash_password(b"correct horse")
            .unwrap()
            .to_string();
        assert!(needs_rehash(&argon2i, &cheap()));
        let old_version = Argon2::new(Algorithm::Argon2id, Version::V0x10, cheap())
            .hash_password(b"correct horse")
            .unwrap()
            .to_string();
        assert!(needs_rehash(&old_version, &cheap()));
    }
}
