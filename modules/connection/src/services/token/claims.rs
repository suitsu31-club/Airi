//! The claims of the tokens the token endpoint issues, as pure functions.

use crate::utils::time::unix_ms;
use serde::Serialize;
use time::PrimitiveDateTime;

/// The scopes of a `scope` parameter (RFC 6749 §3.3): sorted and
/// deduplicated.
pub fn parse_scope(text: &str) -> Vec<String> {
    let mut scopes: Vec<String> = text
        .split(' ')
        .filter(|scope| !scope.is_empty())
        .map(str::to_owned)
        .collect();
    scopes.sort_unstable();
    scopes.dedup();
    scopes
}

/// The `amr` values (RFC 8176) of the methods named `methods`
/// ([`method::name`](auth::utils::method::name)), in order of first
/// appearance, then `mfa` when two or more distinct methods were used.
pub fn amr(methods: &[String]) -> Vec<&'static str> {
    let mut values = Vec::new();
    let mut distinct: Vec<&str> = Vec::new();
    for method in methods {
        if !distinct.contains(&method.as_str()) {
            distinct.push(method);
        }
        let value = match method.as_str() {
            "password" => "pwd",
            "totp" | "recovery_code" | "email_code" => "otp",
            "passkey" => "hwk",
            "magic_link" => "email",
            "upstream" => "fed",
            _ => continue,
        };
        if !values.contains(&value) {
            values.push(value);
        }
    }
    if distinct.len() >= 2 {
        values.push("mfa");
    }
    values
}

/// The claims of an ID token (OpenID Connect Core §2).
#[derive(Debug, Clone, Serialize)]
pub struct IdTokenClaims {
    pub iss: String,
    /// The member's ID.
    pub sub: String,
    /// The client's ID.
    pub aud: String,
    pub exp: i64,
    pub iat: i64,
    pub auth_time: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nonce: Option<String>,
    pub amr: Vec<&'static str>,
    /// The member's session the grant is bound to (OpenID Connect
    /// Back-Channel Logout 1.0 §2.1).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sid: Option<String>,
    /// The claims about the member the scopes release
    /// ([`MemberClaims`](crate::services::claims::MemberClaims)).
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// Unix seconds of the UTC time `at`.
pub fn unix_secs(at: PrimitiveDateTime) -> i64 {
    unix_ms(at).div_euclid(1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(methods: &[&str]) -> Vec<String> {
        methods.iter().map(|m| (*m).to_owned()).collect()
    }

    #[test]
    fn amr_names_each_kind_of_method_once_and_flags_mfa() {
        assert_eq!(amr(&names(&["passkey"])), ["hwk"]);
        assert_eq!(amr(&names(&["password", "totp"])), ["pwd", "otp", "mfa"]);
        assert_eq!(amr(&names(&["totp", "recovery_code"])), ["otp", "mfa"]);
    }

    #[test]
    fn a_scope_parameter_is_sorted_and_deduplicated() {
        assert_eq!(
            parse_scope("profile openid  profile"),
            ["openid", "profile"]
        );
        assert!(parse_scope("").is_empty());
    }
}
