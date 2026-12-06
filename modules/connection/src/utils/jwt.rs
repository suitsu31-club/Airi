//! Signed JWTs (RFC 7519) in the compact JWS serialization (RFC 7515),
//! signed RS256 with a signing key's PKCS#8 DER.

use crate::utils::signing_key::ALGORITHM;
use anyhow::anyhow;
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::rsa::KeyPair;
use aws_lc_rs::signature::RSA_PKCS1_SHA256;
use base::Error;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use kanau::message::SerializeError;
use serde::Serialize;
use uuid::Uuid;

/// The JOSE header of every token.
#[derive(Serialize)]
struct Header {
    alg: &'static str,
    typ: &'static str,
    kid: String,
}

/// A compact JWS (RS256) of `claims`, signed with the PKCS#8 key `pkcs8`
/// whose ID is `kid`.
pub fn sign_rs256(kid: Uuid, pkcs8: &[u8], claims: &impl Serialize) -> Result<String, Error> {
    let header = serde_json::to_vec(&Header {
        alg: ALGORITHM,
        typ: "JWT",
        kid: kid.to_string(),
    })
    .map_err(SerializeError::from)?;
    let claims = serde_json::to_vec(claims).map_err(SerializeError::from)?;
    let mut jws = URL_SAFE_NO_PAD.encode(header);
    jws.push('.');
    URL_SAFE_NO_PAD.encode_string(claims, &mut jws);
    let key = KeyPair::from_pkcs8(pkcs8)
        .map_err(|error| Error::Io(anyhow!("a stored signing key is unreadable: {error}")))?;
    let mut signature = vec![0; key.public_modulus_len()];
    key.sign(
        &RSA_PKCS1_SHA256,
        &SystemRandom::new(),
        jws.as_bytes(),
        &mut signature,
    )
    .map_err(|_| Error::Io(anyhow!("could not sign a token")))?;
    jws.push('.');
    URL_SAFE_NO_PAD.encode_string(signature, &mut jws);
    Ok(jws)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::signing_key::{generate_rsa_key, public_jwk};
    use aws_lc_rs::signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents};
    use serde_json::{Value, json};

    #[test]
    fn a_relying_party_verifies_the_token_with_the_published_jwk() {
        let pkcs8 = generate_rsa_key().unwrap();
        let kid = Uuid::now_v7();
        let jws = sign_rs256(kid, &pkcs8, &json!({ "sub": "someone" })).unwrap();

        let parts: Vec<&str> = jws.split('.').collect();
        let [header, claims, signature] = parts.as_slice() else {
            panic!("not a compact JWS: {jws}");
        };
        let header: Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(header).unwrap()).unwrap();
        assert_eq!(
            header,
            json!({ "alg": "RS256", "typ": "JWT", "kid": kid.to_string() })
        );
        let claims: Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(claims).unwrap()).unwrap();
        assert_eq!(claims["sub"], "someone");

        let jwk = serde_json::to_value(public_jwk(kid, &pkcs8).unwrap()).unwrap();
        let component = |name: &str| URL_SAFE_NO_PAD.decode(jwk[name].as_str().unwrap()).unwrap();
        let signed = &jws[..jws.rfind('.').unwrap()];
        RsaPublicKeyComponents {
            n: component("n"),
            e: component("e"),
        }
        .verify(
            &RSA_PKCS1_2048_8192_SHA256,
            signed.as_bytes(),
            &URL_SAFE_NO_PAD.decode(signature).unwrap(),
        )
        .unwrap();
    }
}
