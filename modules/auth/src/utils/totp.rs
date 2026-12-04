//! TOTP (RFC 6238) as every authenticator app reads it: HMAC-SHA1, six
//! digits, 30-second steps, with totp-rs.
//!
//! A code is accepted for the current step and one on either side, so a
//! clock off by up to 30 seconds still works. Refusing a code whose step
//! was used already is the caller's: it stores the last step accepted.

use totp_rs::{Algorithm, Builder, Totp, TotpError};

/// Bytes of a new secret: 160 bits, as RFC 4226 recommends.
pub const SECRET_LEN: usize = 20;
/// Seconds a step lasts.
const STEP_SECS: u64 = 30;
/// Steps a code may be off by, either way.
const SKEW: u16 = 1;
const DIGITS: u8 = 6;

/// A fresh secret.
pub fn generate_secret() -> Vec<u8> {
    let mut secret = vec![0_u8; SECRET_LEN];
    rand::fill(secret.as_mut_slice());
    secret
}

/// `text` without `:`, which the otpauth label reserves as its separator.
fn label_part(text: &str) -> String {
    text.replace(':', " ").trim().to_owned()
}

fn totp(secret: &[u8], issuer: &str, account: &str) -> Result<Totp, TotpError> {
    Builder::new()
        .with_algorithm(Algorithm::SHA1)
        .with_digits(DIGITS)
        .with_skew(SKEW)
        .with_step_duration(STEP_SECS)
        .with_secret(secret.to_vec())
        .with_issuer(Some(label_part(issuer)).filter(|issuer| !issuer.is_empty()))
        .with_account_name(label_part(account))
        .build()
}

/// The `otpauth://totp/…` URI an authenticator app scans as a QR code,
/// labelled `issuer:account`. An error for a secret shorter than 128 bits
/// or an `account` with nothing but colons and spaces.
pub fn uri(secret: &[u8], issuer: &str, account: &str) -> Result<String, TotpError> {
    totp(secret, issuer, account)?.to_url()
}

/// `secret` in unpadded base32, for typing into an app by hand.
pub fn secret_base32(secret: &[u8]) -> String {
    totp_rs::Secret::from(secret).to_base32()
}

/// The step `code` is valid for at `unix_secs`, if any. Spaces in `code`
/// are ignored, as an app shows `123 456`. `None` also for a secret
/// shorter than 128 bits.
pub fn check(secret: &[u8], code: &str, unix_secs: u64) -> Option<u64> {
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    totp(secret, "", "").ok()?.check(&code, unix_secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The SHA-1 secret of RFC 6238's test vectors.
    const RFC_SECRET: &[u8] = b"12345678901234567890";

    #[test]
    fn codes_match_the_rfc_test_vectors() {
        // RFC 6238, appendix B, truncated to six digits.
        for (time, code) in [
            (59, "287082"),
            (1_111_111_109, "081804"),
            (1_234_567_890, "005924"),
            (2_000_000_000, "279037"),
        ] {
            assert_eq!(check(RFC_SECRET, code, time), Some(time / 30), "{time}");
        }
    }

    #[test]
    fn a_code_is_accepted_one_step_either_side() {
        // The code of step 41152263 (1234567890 / 30).
        let code = "005924";
        let at = 41_152_263 * 30;
        assert_eq!(check(RFC_SECRET, code, at), Some(41_152_263));
        assert_eq!(check(RFC_SECRET, code, at - 30), Some(41_152_263));
        assert_eq!(check(RFC_SECRET, code, at + 59), Some(41_152_263));
        assert_eq!(check(RFC_SECRET, code, at - 31), None);
        assert_eq!(check(RFC_SECRET, code, at + 60), None);
        assert_eq!(check(RFC_SECRET, "005 924", at), Some(41_152_263));
        assert_eq!(check(RFC_SECRET, "005925", at), None);
        assert_eq!(check(RFC_SECRET, "+05924", at), None);
        assert_eq!(check(b"short", code, at), None);
    }

    #[test]
    fn the_uri_names_the_site_and_the_member() {
        let uri = uri(RFC_SECRET, "Club: West", "ann").unwrap();
        assert_eq!(
            uri,
            format!(
                "otpauth://totp/Club%20%20West:ann?secret={}&issuer=Club%20%20West",
                secret_base32(RFC_SECRET)
            )
        );
        assert_eq!(
            secret_base32(RFC_SECRET),
            "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"
        );
        assert!(generate_secret().len() == SECRET_LEN);
        assert_ne!(generate_secret(), generate_secret());
    }
}
