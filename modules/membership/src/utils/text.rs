//! The text rules of the directory: usernames (and group slugs), display
//! names (and group names), locales and group descriptions.
//!
//! Each rule is a pure function with a [`PureVerifier`]; services take the
//! proven value (`Proven<String, ValidUsername>`), and the caller maps a
//! denial to its own error:
//!
//! ```ignore
//! use wakuwaku::proof::ValidateError;
//!
//! let username = match VALID_USERNAME.prove(username) {
//!     Ok(username) => username,
//!     Err(ValidateError::Deny(_)) => return Err(Error::InvalidInput),
//!     Err(ValidateError::IoError(never)) => match never {},
//! };
//! ```

use std::convert::Infallible;
use unicode_normalization::is_nfc;
use unicode_segmentation::UnicodeSegmentation;
use wakuwaku::proof::{DeniedReason, PureVerifier, ValidateError};

/// The username or slug breaks [`is_username`].
pub static INVALID_USERNAME: DeniedReason = DeniedReason(
    "must be 1-39 lowercase ASCII letters and digits, with single hyphens between them",
);
/// The display name breaks [`is_display_name`].
pub static INVALID_DISPLAY_NAME: DeniedReason = DeniedReason(
    "must be 1-64 characters in NFC, without surrounding spaces, control or invisible characters",
);
/// The locale breaks [`is_locale`].
pub static INVALID_LOCALE: DeniedReason = DeniedReason("must be a BCP 47 language tag");
/// The description breaks [`is_group_description`].
pub static INVALID_GROUP_DESCRIPTION: DeniedReason = DeniedReason(
    "must be at most 1024 characters in NFC, without control characters other than line feeds or bidi overrides",
);

/// A member or service account username, or a group slug: 1–39 bytes of
/// `a-z` and `0-9`, with single hyphens only between them.
pub fn is_username(text: &str) -> bool {
    let bytes = text.as_bytes();
    let alphanumeric = |b: &u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    (1..=39).contains(&bytes.len())
        && bytes.first().is_some_and(alphanumeric)
        && bytes.last().is_some_and(alphanumeric)
        && bytes.iter().all(|b| alphanumeric(b) || *b == b'-')
        && !text.contains("--")
}

/// Invisible characters a display name must not contain. U+200D (zero
/// width joiner), U+FE0F and the tag characters stay allowed: emoji need
/// them.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{17B4}'
            | '\u{17B5}'
            | '\u{180E}'
            | '\u{200B}'
            | '\u{200C}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FEFF}'
            | '\u{FFA0}'
    )
}

/// A display name, also used for group names: NFC, no leading or trailing
/// whitespace, 1–64 grapheme clusters, no control characters and no
/// invisible or bidi-control characters except those emoji need.
pub fn is_display_name(text: &str) -> bool {
    is_nfc(text)
        && text.trim() == text
        && (1..=64).contains(&text.graphemes(true).count())
        && !text.chars().any(|c| c.is_control() || is_invisible(c))
}

/// A BCP 47 language tag, as loosely as the database checks it:
/// `^[A-Za-z]{2,3}(-[A-Za-z0-9]{1,8})*$`.
pub fn is_locale(text: &str) -> bool {
    let mut parts = text.split('-');
    let language = parts.next().unwrap_or_default();
    (2..=3).contains(&language.len())
        && language.bytes().all(|b| b.is_ascii_alphabetic())
        && parts.all(|part| {
            (1..=8).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

/// A group description: at most 1024 characters, NFC, no control characters
/// other than `\n`, and no bidi embeddings, overrides or isolates
/// (U+202A–U+202E, U+2066–U+2069).
pub fn is_group_description(text: &str) -> bool {
    text.chars().count() <= 1024
        && is_nfc(text)
        && !text.chars().any(|c| {
            (c.is_control() && c != '\n')
                || ('\u{202A}'..='\u{202E}').contains(&c)
                || ('\u{2066}'..='\u{2069}').contains(&c)
        })
}

/// Evidence that a string is a username ([`is_username`]).
#[derive(Debug)]
pub struct ValidUsername(());

/// Evidence that a string is a display name ([`is_display_name`]).
#[derive(Debug)]
pub struct ValidDisplayName(());

/// Evidence that a string is a locale ([`is_locale`]).
#[derive(Debug)]
pub struct ValidLocale(());

/// Evidence that a string is a group description ([`is_group_description`]).
#[derive(Debug)]
pub struct ValidGroupDescription(());

fn check_username(text: &str) -> Result<ValidUsername, ValidateError<Infallible>> {
    if is_username(text) {
        Ok(ValidUsername(()))
    } else {
        Err(ValidateError::Deny(INVALID_USERNAME))
    }
}

fn check_display_name(text: &str) -> Result<ValidDisplayName, ValidateError<Infallible>> {
    if is_display_name(text) {
        Ok(ValidDisplayName(()))
    } else {
        Err(ValidateError::Deny(INVALID_DISPLAY_NAME))
    }
}

fn check_locale(text: &str) -> Result<ValidLocale, ValidateError<Infallible>> {
    if is_locale(text) {
        Ok(ValidLocale(()))
    } else {
        Err(ValidateError::Deny(INVALID_LOCALE))
    }
}

fn check_group_description(text: &str) -> Result<ValidGroupDescription, ValidateError<Infallible>> {
    if is_group_description(text) {
        Ok(ValidGroupDescription(()))
    } else {
        Err(ValidateError::Deny(INVALID_GROUP_DESCRIPTION))
    }
}

/// The check for usernames and group slugs.
pub static VALID_USERNAME: PureVerifier<String, ValidUsername, str> =
    PureVerifier::new(check_username);
/// The check for display names and group names.
pub static VALID_DISPLAY_NAME: PureVerifier<String, ValidDisplayName, str> =
    PureVerifier::new(check_display_name);
/// The check for locales.
pub static VALID_LOCALE: PureVerifier<String, ValidLocale, str> = PureVerifier::new(check_locale);
/// The check for group descriptions.
pub static VALID_GROUP_DESCRIPTION: PureVerifier<String, ValidGroupDescription, str> =
    PureVerifier::new(check_group_description);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usernames() {
        for ok in ["a", "a-b", "0", &"a".repeat(39)] {
            assert!(is_username(ok), "{ok:?}");
        }
        for bad in ["", "-a", "a-", "a--b", "A", "a_b", "é", &"a".repeat(40)] {
            assert!(!is_username(bad), "{bad:?}");
        }
    }

    #[test]
    fn display_names() {
        assert!(is_display_name("Haruki"));
        assert!(is_display_name(&"あ".repeat(64)));
        assert!(!is_display_name(&"あ".repeat(65)));
        // Family emoji: several code points joined by U+200D, one grapheme.
        assert!(is_display_name("👨\u{200D}👩\u{200D}👧"));
        // "é" as e + combining acute is NFD.
        assert!(!is_display_name("Ame\u{0301}lie"));
        assert!(!is_display_name("evil\u{202E}txt"));
        assert!(!is_display_name(" Haruki"));
        assert!(!is_display_name("Haruki "));
        assert!(!is_display_name(""));
        assert!(!is_display_name("a\u{200B}b"));
        assert!(!is_display_name("a\nb"));
    }

    #[test]
    fn locales() {
        for ok in ["en", "ja-JP", "zh-Hant-TW", "yue"] {
            assert!(is_locale(ok), "{ok:?}");
        }
        for bad in ["", "e", "engl", "en-", "en--US", "en-123456789", "en_US"] {
            assert!(!is_locale(bad), "{bad:?}");
        }
    }

    #[test]
    fn group_descriptions() {
        assert!(is_group_description(""));
        assert!(is_group_description("line one\nline two"));
        assert!(is_group_description(&"x".repeat(1024)));
        assert!(!is_group_description(&"x".repeat(1025)));
        assert!(!is_group_description("tab\there"));
        assert!(!is_group_description("a\u{2067}b"));
        assert!(!is_group_description("e\u{0301}"));
    }
}
