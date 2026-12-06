//! SAML certificates: the self-signed ones this identity provider signs
//! with, and the ones service providers give, in the forms metadata and
//! administrators use (DER, PEM, bare base64, SHA-256 fingerprint).

use anyhow::anyhow;
use aws_lc_rs::digest::{SHA256, digest};
use base::Error;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use itertools::Itertools;
use rcgen::{CertificateParams, DnType, KeyPair, KeyUsagePurpose};
use time::{Duration, PrimitiveDateTime};

/// How long a certificate is valid: 10 years. Service providers seldom
/// check notAfter, and certificates rotate only when an administrator says
/// so.
pub const CERTIFICATE_VALIDITY: Duration = Duration::days(3650);

/// The subject common name of every certificate this provider creates.
pub const CERTIFICATE_COMMON_NAME: &str = "Airi SAML IdP";

/// The largest certificate accepted, in bytes of DER.
const MAX_CERTIFICATE_LEN: usize = 16_384;

const PEM_BEGIN: &str = "-----BEGIN CERTIFICATE-----";
const PEM_END: &str = "-----END CERTIFICATE-----";

/// A self-signed certificate for the RSA key `pkcs8` (PKCS#8 DER), valid
/// from `now` (whole seconds) for [`CERTIFICATE_VALIDITY`]: its DER and its
/// notAfter. CPU-bound: run it on a blocking thread.
pub fn self_signed_certificate(
    pkcs8: &[u8],
    now: PrimitiveDateTime,
) -> Result<(Vec<u8>, PrimitiveDateTime), Error> {
    let failed =
        |error: rcgen::Error| Error::Io(anyhow!("could not create a SAML certificate: {error}"));
    let not_before = now
        .replace_nanosecond(0)
        .map_err(|error| Error::Io(anyhow!("could not create a SAML certificate: {error}")))?;
    let not_after = not_before
        .checked_add(CERTIFICATE_VALIDITY)
        .ok_or_else(|| Error::Io(anyhow!("a SAML certificate would expire out of range")))?;
    let key = KeyPair::try_from(pkcs8).map_err(failed)?;
    let mut params = CertificateParams::default();
    params
        .distinguished_name
        .push(DnType::CommonName, CERTIFICATE_COMMON_NAME);
    params.not_before = not_before.assume_utc();
    params.not_after = not_after.assume_utc();
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    let certificate = params.self_signed(&key).map_err(failed)?;
    Ok((certificate.der().to_vec(), not_after))
}

/// The DER of one certificate given as a PEM `CERTIFICATE` block or as bare
/// base64. `InvalidInput` unless it is one well-formed X.509 certificate of
/// at most 16384 bytes.
pub fn certificate_der(text: &str) -> Result<Vec<u8>, Error> {
    let base64: String = text
        .lines()
        .map(str::trim)
        .filter(|line| *line != PEM_BEGIN && *line != PEM_END)
        .flat_map(str::chars)
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    let der = STANDARD.decode(base64).map_err(|_| Error::InvalidInput)?;
    if !(1..=MAX_CERTIFICATE_LEN).contains(&der.len()) {
        return Err(Error::InvalidInput);
    }
    match x509_parser::parse_x509_certificate(&der) {
        Ok(([], _)) => Ok(der),
        _ => Err(Error::InvalidInput),
    }
}

/// `der` as a PEM block labelled `label`, wrapped at 64 characters, ending
/// with a newline.
fn pem(label: &str, der: &[u8]) -> String {
    let base64 = STANDARD.encode(der);
    // Base64 is ASCII, so every chunk is UTF-8.
    let lines = base64
        .as_bytes()
        .chunks(64)
        .map(|line| std::str::from_utf8(line).unwrap_or_default())
        .join("\n");
    format!("-----BEGIN {label}-----\n{lines}\n-----END {label}-----\n")
}

/// `der` as a PEM `CERTIFICATE` block, wrapped at 64 characters, ending
/// with a newline.
pub fn certificate_pem(der: &[u8]) -> String {
    pem("CERTIFICATE", der)
}

/// The private key `pkcs8` (PKCS#8 DER) as an unencrypted PEM `PRIVATE KEY`
/// block, wrapped at 64 characters, ending with a newline: the only form
/// saml-rs takes a signing key in.
pub fn private_key_pem(pkcs8: &[u8]) -> String {
    pem("PRIVATE KEY", pkcs8)
}

/// `der` as unwrapped base64, as metadata carries it.
pub fn certificate_base64(der: &[u8]) -> String {
    STANDARD.encode(der)
}

/// The SHA-256 of `der` as colon-separated uppercase hex pairs.
pub fn sha256_fingerprint(der: &[u8]) -> String {
    digest(&SHA256, der)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .join(":")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::signing_key::generate_rsa_key;
    use rcgen::PublicKeyData;
    use time::macros::datetime;

    const NOW: PrimitiveDateTime = datetime!(2026-12-01 12:34:56.789);

    fn certificate() -> Vec<u8> {
        let pkcs8 = generate_rsa_key().unwrap();
        self_signed_certificate(&pkcs8, NOW).unwrap().0
    }

    #[test]
    fn a_generated_certificate_is_self_signed_for_the_key_and_valid_ten_years() {
        let pkcs8 = generate_rsa_key().unwrap();
        let (der, not_after) = self_signed_certificate(&pkcs8, NOW).unwrap();
        assert_eq!(not_after, datetime!(2036-11-28 12:34:56));
        let (rest, cert) = x509_parser::parse_x509_certificate(&der).unwrap();
        assert!(rest.is_empty());
        assert_eq!(
            cert.validity().not_before.timestamp(),
            datetime!(2026-12-01 12:34:56).assume_utc().unix_timestamp()
        );
        assert_eq!(
            cert.validity().not_after.timestamp(),
            not_after.assume_utc().unix_timestamp()
        );
        let common_name = cert.subject().iter_common_name().next().unwrap();
        assert_eq!(common_name.as_str().unwrap(), CERTIFICATE_COMMON_NAME);
        let key = KeyPair::try_from(pkcs8.as_slice()).unwrap();
        assert_eq!(cert.public_key().raw, key.subject_public_key_info());
    }

    #[test]
    fn pem_and_bare_base64_read_back_as_the_same_der() {
        let der = certificate();
        let pem = certificate_pem(&der);
        assert!(pem.starts_with("-----BEGIN CERTIFICATE-----\n"));
        assert!(pem.ends_with("-----END CERTIFICATE-----\n"));
        assert!(pem.lines().all(|line| line.len() <= 64));
        assert_eq!(certificate_der(&pem).unwrap(), der);
        assert_eq!(certificate_der(&certificate_base64(&der)).unwrap(), der);
        assert_eq!(certificate_der(&pem.replace('\n', "\r\n")).unwrap(), der);
    }

    #[test]
    fn anything_but_one_certificate_is_refused() {
        assert!(matches!(certificate_der(""), Err(Error::InvalidInput)));
        assert!(matches!(
            certificate_der("not base64!"),
            Err(Error::InvalidInput)
        ));
        assert!(matches!(
            certificate_der(&STANDARD.encode(b"garbage")),
            Err(Error::InvalidInput)
        ));
        let der = certificate();
        let mut two = der.clone();
        two.extend_from_slice(&der);
        assert!(matches!(
            certificate_der(&certificate_base64(&two)),
            Err(Error::InvalidInput)
        ));
    }

    #[test]
    fn a_fingerprint_is_32_colon_separated_uppercase_pairs() {
        let fingerprint = sha256_fingerprint(b"abc");
        assert_eq!(fingerprint.len(), 95);
        assert_eq!(fingerprint.split(':').count(), 32);
        assert!(fingerprint.starts_with("BA:78:16:BF"));
    }
}
