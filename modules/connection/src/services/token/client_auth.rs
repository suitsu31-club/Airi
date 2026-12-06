//! How a client authenticates to the token, revocation and introspection
//! endpoints (RFC 6749 §2.3.1), as a pure function of the request.

use super::TokenError;
use crate::services::authorization::request::Params;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

/// The credentials a request presents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientCredentials {
    /// `client_secret_basic`: the `Authorization: Basic` header.
    Basic { id: String, secret: String },
    /// `client_secret_post`: `client_id` and `client_secret` in the body.
    Post { id: String, secret: String },
    /// `none`: a public client names itself with `client_id` only.
    None { id: String },
}

impl ClientCredentials {
    /// The client ID the request names.
    pub fn id(&self) -> &str {
        match self {
            Self::Basic { id, .. } | Self::Post { id, .. } | Self::None { id } => id,
        }
    }

    /// The secret, unless the client sent none.
    pub fn secret(&self) -> Option<&str> {
        match self {
            Self::Basic { secret, .. } | Self::Post { secret, .. } => Some(secret),
            Self::None { .. } => None,
        }
    }

    /// Whether they came in the `Authorization` header, so a failure
    /// answers with `WWW-Authenticate`.
    pub const fn is_basic(&self) -> bool {
        matches!(self, Self::Basic { .. })
    }
}

/// The credentials of a request with body `params` and `Authorization`
/// header `authorization`:
///
/// 1. With the header, `Basic` and base64 of the form-encoded `id:secret`;
///    the body may repeat the same `client_id` but carry no
///    `client_secret`.
/// 2. Else `client_id` and `client_secret` in the body.
/// 3. Else `client_id` alone.
pub fn client_credentials(
    params: &Params,
    authorization: Option<&str>,
) -> Result<ClientCredentials, TokenError> {
    let body_id = params.single("client_id");
    let body_secret = params.single("client_secret");
    if let Some(header) = authorization {
        let (id, secret) = basic(header).ok_or(TokenError::InvalidClient { basic: true })?;
        if body_secret.is_some() {
            return Err(TokenError::InvalidRequest(
                "use one client authentication method",
            ));
        }
        if body_id.is_some_and(|body_id| body_id != id) {
            return Err(TokenError::InvalidRequest(
                "client_id does not match the credentials",
            ));
        }
        return Ok(ClientCredentials::Basic { id, secret });
    }
    match (body_id, body_secret) {
        (Some(id), Some(secret)) => Ok(ClientCredentials::Post {
            id: id.to_owned(),
            secret: secret.to_owned(),
        }),
        (Some(id), None) => Ok(ClientCredentials::None { id: id.to_owned() }),
        (None, _) => Err(TokenError::InvalidClient { basic: false }),
    }
}

/// The ID and secret of a `Basic` header.
fn basic(header: &str) -> Option<(String, String)> {
    let (scheme, encoded) = header.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("Basic") {
        return None;
    }
    let decoded = String::from_utf8(STANDARD.decode(encoded.trim()).ok()?).ok()?;
    let (id, secret) = decoded.split_once(':')?;
    Some((form_decode(id)?, form_decode(secret)?))
}

/// `raw` decoded as `application/x-www-form-urlencoded` (RFC 6749 §2.3.1
/// encodes the ID and secret so); `None` if it holds a raw `&` or `=`.
fn form_decode(raw: &str) -> Option<String> {
    if raw.contains(['&', '=']) {
        return None;
    }
    Some(
        url::form_urlencoded::parse(raw.as_bytes())
            .next()
            .map_or_else(String::new, |(key, _)| key.into_owned()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::authorization::request::parse_params;

    fn params(pairs: &[(&str, &str)]) -> Params {
        parse_params(
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        )
    }

    fn basic_header(raw: &str) -> String {
        format!("Basic {}", STANDARD.encode(raw))
    }

    #[test]
    fn basic_credentials_are_form_decoded() {
        let header = basic_header("app%2D1:cs%5Fabc");
        assert_eq!(
            client_credentials(&params(&[("client_id", "app-1")]), Some(&header)).unwrap(),
            ClientCredentials::Basic {
                id: "app-1".to_owned(),
                secret: "cs_abc".to_owned(),
            }
        );
    }

    #[test]
    fn two_authentication_methods_are_a_bad_request() {
        let header = basic_header("app:cs_abc");
        let error =
            client_credentials(&params(&[("client_secret", "cs_abc")]), Some(&header)).unwrap_err();
        assert_eq!(error.code(), "invalid_request");
        let error =
            client_credentials(&params(&[("client_id", "other")]), Some(&header)).unwrap_err();
        assert_eq!(error.code(), "invalid_request");
    }

    #[test]
    fn a_malformed_header_fails_authentication() {
        for header in ["Bearer x", "Basic !!!", &basic_header("no-colon")] {
            assert!(
                matches!(
                    client_credentials(&params(&[]), Some(header)),
                    Err(TokenError::InvalidClient { basic: true })
                ),
                "{header}"
            );
        }
    }

    #[test]
    fn body_credentials_post_or_name_a_public_client() {
        assert_eq!(
            client_credentials(
                &params(&[("client_id", "app"), ("client_secret", "cs_abc")]),
                None
            )
            .unwrap(),
            ClientCredentials::Post {
                id: "app".to_owned(),
                secret: "cs_abc".to_owned(),
            }
        );
        assert_eq!(
            client_credentials(&params(&[("client_id", "app")]), None).unwrap(),
            ClientCredentials::None {
                id: "app".to_owned()
            }
        );
    }

    #[test]
    fn no_credentials_fail_authentication() {
        for pairs in [&[][..], &[("client_secret", "cs_abc")][..]] {
            assert!(matches!(
                client_credentials(&params(pairs), None),
                Err(TokenError::InvalidClient { basic: false })
            ));
        }
    }
}
