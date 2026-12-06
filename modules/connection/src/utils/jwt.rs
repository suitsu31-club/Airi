//! Signed JWTs (RFC 7519) in the compact JWS serialization (RFC 7515),
//! signed RS256 with a signing key's PKCS#8 DER, and verifying the ones
//! this provider signed.

use crate::utils::signing_key::ALGORITHM;
use anyhow::anyhow;
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::rsa::{KeyPair, PublicKeyComponents};
use aws_lc_rs::signature::KeyPair as _;
use aws_lc_rs::signature::{RSA_PKCS1_2048_8192_SHA256, RSA_PKCS1_SHA256};
use base::Error;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use kanau::message::SerializeError;
use serde::Serialize;
use serde_json::{Map, Value};
use uuid::Uuid;

/// The `typ` of ID tokens.
pub const JWT_TYPE: &str = "JWT";
/// The `typ` of back-channel logout tokens (OpenID Connect Back-Channel
/// Logout 1.0 §2.4).
pub const LOGOUT_TOKEN_TYPE: &str = "logout+jwt";

/// The longest token [`verify_rs256`] reads, in bytes.
const MAX_JWS_LEN: usize = 16_384;

/// The JOSE header of every token.
#[derive(Serialize)]
struct Header<'a> {
    alg: &'static str,
    typ: &'a str,
    kid: String,
}

/// A compact JWS (RS256) of `claims` with header type `typ`, signed with
/// the PKCS#8 key `pkcs8` whose ID is `kid`.
pub fn sign_rs256(
    kid: Uuid,
    pkcs8: &[u8],
    typ: &str,
    claims: &impl Serialize,
) -> Result<String, Error> {
    let header = serde_json::to_vec(&Header {
        alg: ALGORITHM,
        typ,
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

/// The claims of `jws`, a compact JWS (RS256) signed with the PKCS#8 key
/// `key_of` finds for its `kid`. `None` when it is longer than 16 KiB, is
/// not three base64url parts, its header is not RS256 with a UUID `kid`,
/// no key has the `kid`, the signature does not verify, or the claims are
/// not a JSON object. Times (`exp`, …) are not checked.
pub fn verify_rs256<'k>(
    jws: &str,
    key_of: impl Fn(Uuid) -> Option<&'k [u8]>,
) -> Option<Map<String, Value>> {
    if jws.len() > MAX_JWS_LEN {
        return None;
    }
    let (signing_input, signature) = jws.rsplit_once('.')?;
    let (header, claims) = signing_input.split_once('.')?;
    if claims.contains('.') {
        return None;
    }
    let header: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(header).ok()?).ok()?;
    if header.get("alg")?.as_str()? != ALGORITHM {
        return None;
    }
    let kid = Uuid::parse_str(header.get("kid")?.as_str()?).ok()?;
    let key = KeyPair::from_pkcs8(key_of(kid)?).ok()?;
    let public = PublicKeyComponents::<Vec<u8>>::from(key.public_key());
    let signature = URL_SAFE_NO_PAD.decode(signature).ok()?;
    public
        .verify(
            &RSA_PKCS1_2048_8192_SHA256,
            signing_input.as_bytes(),
            &signature,
        )
        .ok()?;
    match serde_json::from_slice(&URL_SAFE_NO_PAD.decode(claims).ok()?).ok()? {
        Value::Object(claims) => Some(claims),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::signing_key::{generate_rsa_key, public_jwk};
    use aws_lc_rs::signature::RsaPublicKeyComponents;
    use serde_json::json;

    #[test]
    fn a_relying_party_verifies_the_token_with_the_published_jwk() {
        let pkcs8 = generate_rsa_key().unwrap();
        let kid = Uuid::now_v7();
        let jws = sign_rs256(kid, &pkcs8, JWT_TYPE, &json!({ "sub": "someone" })).unwrap();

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

    #[test]
    fn a_signed_token_verifies_and_a_tampered_one_does_not() {
        let pkcs8 = generate_rsa_key().unwrap();
        let kid = Uuid::now_v7();
        let key_of = |id: Uuid| (id == kid).then_some(pkcs8.as_slice());
        let jws = sign_rs256(kid, &pkcs8, JWT_TYPE, &json!({ "sub": "someone" })).unwrap();
        let claims = verify_rs256(&jws, key_of).unwrap();
        assert_eq!(claims["sub"], "someone");

        let parts: Vec<&str> = jws.split('.').collect();
        let changed = URL_SAFE_NO_PAD.encode(br#"{"sub":"someone-else"}"#);
        let tampered = format!("{}.{changed}.{}", parts[0], parts[2]);
        assert!(verify_rs256(&tampered, key_of).is_none());

        let unknown_kid = sign_rs256(Uuid::now_v7(), &pkcs8, JWT_TYPE, &json!({})).unwrap();
        assert!(verify_rs256(&unknown_kid, key_of).is_none());

        let none_header = URL_SAFE_NO_PAD
            .encode(serde_json::to_vec(&json!({ "alg": "none", "kid": kid.to_string() })).unwrap());
        let unsigned = format!("{none_header}.{}.", parts[1]);
        assert!(verify_rs256(&unsigned, key_of).is_none());
    }
}
