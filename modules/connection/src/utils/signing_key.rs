//! RSA-2048 signing keys (RS256): generating one, and its public half as a
//! JWK (RFC 7517) relying parties verify tokens with.

use anyhow::anyhow;
use aws_lc_rs::encoding::{AsDer, Pkcs8V1Der};
use aws_lc_rs::rsa::{KeyPair, KeySize, PublicKeyComponents};
use aws_lc_rs::signature::KeyPair as _;
use base::Error;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Serialize;
use uuid::Uuid;

/// The JWS algorithm every key signs with.
pub const ALGORITHM: &str = "RS256";

/// A fresh RSA-2048 private key, as PKCS#8 DER. CPU-bound for tens of
/// milliseconds: run it on a blocking thread.
pub fn generate_rsa_key() -> Result<Vec<u8>, Error> {
    let key = KeyPair::generate(KeySize::Rsa2048)
        .map_err(|_| Error::Io(anyhow!("could not generate an RSA key")))?;
    let der = AsDer::<Pkcs8V1Der>::as_der(&key)
        .map_err(|_| Error::Io(anyhow!("could not encode an RSA key")))?;
    Ok(der.as_ref().to_vec())
}

/// The public half of a signing key, as the JWKS document lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Jwk {
    /// Always `RSA`.
    kty: &'static str,
    /// Always `sig`.
    #[serde(rename = "use")]
    use_: &'static str,
    /// Always `RS256`.
    alg: &'static str,
    /// The key's ID.
    pub kid: String,
    /// The modulus, big-endian without leading zeros, base64url.
    n: String,
    /// The public exponent, likewise.
    e: String,
}

/// The JWK of the key `id` whose private key is `pkcs8`.
pub fn public_jwk(id: Uuid, pkcs8: &[u8]) -> Result<Jwk, Error> {
    let key = KeyPair::from_pkcs8(pkcs8)
        .map_err(|error| Error::Io(anyhow!("a stored signing key is unreadable: {error}")))?;
    let public = PublicKeyComponents::<Vec<u8>>::from(key.public_key());
    Ok(Jwk {
        kty: "RSA",
        use_: "sig",
        alg: ALGORITHM,
        kid: id.to_string(),
        n: URL_SAFE_NO_PAD.encode(public.n),
        e: URL_SAFE_NO_PAD.encode(public.e),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_lc_rs::rand::SystemRandom;
    use aws_lc_rs::signature::{
        RSA_PKCS1_2048_8192_SHA256, RSA_PKCS1_SHA256, RsaPublicKeyComponents,
    };

    #[test]
    fn a_relying_party_verifies_with_the_published_jwk() {
        let pkcs8 = generate_rsa_key().unwrap();
        let id = Uuid::now_v7();
        let jwk = public_jwk(id, &pkcs8).unwrap();
        assert_eq!(jwk.kid, id.to_string());

        let key = KeyPair::from_pkcs8(&pkcs8).unwrap();
        let message = b"header.payload";
        let mut signature = vec![0; key.public_modulus_len()];
        key.sign(
            &RSA_PKCS1_SHA256,
            &SystemRandom::new(),
            message,
            &mut signature,
        )
        .unwrap();

        let n = URL_SAFE_NO_PAD.decode(&jwk.n).unwrap();
        let e = URL_SAFE_NO_PAD.decode(&jwk.e).unwrap();
        assert_eq!(n.len(), 256);
        assert_ne!(n[0], 0);
        assert_eq!(e, [1, 0, 1]);
        RsaPublicKeyComponents { n, e }
            .verify(&RSA_PKCS1_2048_8192_SHA256, message, &signature)
            .unwrap();
    }
}
