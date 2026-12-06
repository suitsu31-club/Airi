//! Outbound webhooks under the [Standard Webhooks] scheme: secrets,
//! signatures, which targets may be delivered to, and the retry schedule.
//!
//! [Standard Webhooks]: https://www.standardwebhooks.com/

use aws_lc_rs::hmac::{Context, HMAC_SHA256, Key};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;
use url::{Host, Url};
use zeroize::Zeroizing;

/// What every webhook secret starts with.
pub const SECRET_PREFIX: &str = "whsec_";

/// How many bytes a generated secret's key has.
const SECRET_KEY_LEN: usize = 32;
/// How long a generated secret is: the prefix and the padded base64 key.
const SECRET_LEN: usize = SECRET_PREFIX.len() + SECRET_KEY_LEN.div_ceil(3) * 4;

/// The most attempts one delivery gets before it fails.
pub const MAX_ATTEMPTS: u32 = 10;

/// The wait after failed attempt `n` (1-based), in seconds: the Standard
/// Webhooks example schedule, about 75 h in total.
const RETRY_DELAYS_SECS: [u64; 9] = [5, 300, 1_800, 7_200, 18_000, 36_000, 50_400, 72_000, 86_400];

/// The longest error text a delivery keeps, in characters.
const MAX_ERROR_CHARS: usize = 500;

/// A fresh secret: `whsec_` and the standard base64 of 32 random bytes.
pub fn generate_secret() -> Zeroizing<String> {
    let mut key = Zeroizing::new([0u8; SECRET_KEY_LEN]);
    rand::fill(key.as_mut_slice());
    let mut secret = Zeroizing::new(String::with_capacity(SECRET_LEN));
    secret.push_str(SECRET_PREFIX);
    STANDARD.encode_string(key.as_slice(), &mut secret);
    secret
}

/// The HMAC key of `secret`, or `None` when it is not `whsec_` and base64.
pub fn secret_key(secret: &str) -> Option<Zeroizing<Vec<u8>>> {
    let encoded = secret.strip_prefix(SECRET_PREFIX)?;
    STANDARD.decode(encoded).ok().map(Zeroizing::new)
}

/// The `webhook-signature` header of the message `msg_id` sent at
/// `timestamp` (Unix seconds) with `body`: `v1,` and the base64 HMAC-SHA256
/// of `msg_id.timestamp.body` under `key`.
pub fn signature(key: &[u8], msg_id: &str, timestamp: i64, body: &str) -> String {
    let mut context = Context::with_key(&Key::new(HMAC_SHA256, key));
    context.update(msg_id.as_bytes());
    context.update(b".");
    context.update(timestamp.to_string().as_bytes());
    context.update(b".");
    context.update(body.as_bytes());
    let tag = context.sign();
    format!("v1,{}", STANDARD.encode(tag.as_ref()))
}

/// Whether `ip` is a public address: not unspecified, loopback, private,
/// link-local, shared (CGNAT), broadcast or multicast. An IPv4-mapped IPv6
/// address is judged as its IPv4 address.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_public_v4(v4),
            None => {
                !(v6.is_unspecified()
                    || v6.is_loopback()
                    || v6.is_multicast()
                    || v6.is_unique_local()
                    || v6.is_unicast_link_local())
            }
        },
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [first, second, ..] = ip.octets();
    // `0.0.0.0/8` is "this network"; `100.64.0.0/10` is shared (CGNAT).
    let this_network = first == 0;
    let shared = first == 100 && (second & 0b1100_0000) == 64;
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || this_network
        || shared)
}

/// Why a URL can't be a webhook target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TargetRefused {
    #[error("the URL must use https")]
    NotHttps,
    #[error("the URL must not carry a username or password")]
    Credentials,
    #[error("the URL must not have a fragment")]
    Fragment,
    #[error("the URL must have a host")]
    NoHost,
    #[error("the URL must point to a public address")]
    NotPublic,
}

/// Whether `url` may be a webhook target: `https` without credentials or a
/// fragment, on a host that isn't `localhost` or a non-public IP literal.
/// `allow_private` lifts the last rule and also allows plain `http`.
///
/// A domain is checked again when it resolves: the delivering client
/// connects only to public addresses unless `allow_private` holds.
pub fn check_target(url: &Url, allow_private: bool) -> Result<(), TargetRefused> {
    match url.scheme() {
        "https" => {}
        "http" if allow_private => {}
        _ => return Err(TargetRefused::NotHttps),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(TargetRefused::Credentials);
    }
    if url.fragment().is_some() {
        return Err(TargetRefused::Fragment);
    }
    let host = url.host().ok_or(TargetRefused::NoHost)?;
    if allow_private {
        return Ok(());
    }
    let public = match host {
        Host::Ipv4(ip) => is_public(IpAddr::V4(ip)),
        Host::Ipv6(ip) => is_public(IpAddr::V6(ip)),
        Host::Domain(domain) => {
            let domain = domain.strip_suffix('.').unwrap_or(domain);
            !(domain.eq_ignore_ascii_case("localhost")
                || domain.to_ascii_lowercase().ends_with(".localhost"))
        }
    };
    if public {
        Ok(())
    } else {
        Err(TargetRefused::NotPublic)
    }
}

/// Where a delivery goes after an attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextState {
    Delivered,
    /// Try again after this long (before jitter).
    Retry(Duration),
    /// No attempt is left.
    Failed,
}

/// Where a delivery goes once `attempts_after` attempts were made, the last
/// of which `succeeded`.
pub fn next_state(attempts_after: u32, succeeded: bool) -> NextState {
    if succeeded {
        return NextState::Delivered;
    }
    if attempts_after >= MAX_ATTEMPTS {
        return NextState::Failed;
    }
    let delay = attempts_after
        .checked_sub(1)
        .and_then(|index| RETRY_DELAYS_SECS.get(index as usize));
    match delay {
        Some(&secs) => NextState::Retry(Duration::from_secs(secs)),
        None => NextState::Failed,
    }
}

/// `text` cut to at most 500 characters on a character boundary, for the
/// delivery log. An empty text becomes `unknown error`.
pub fn truncate_error(text: &str) -> String {
    if text.is_empty() {
        return "unknown error".to_owned();
    }
    match text.char_indices().nth(MAX_ERROR_CHARS) {
        Some((end, _)) => text[..end].to_owned(),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_matches_the_standard_webhooks_vector() {
        let key = secret_key("whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw").unwrap();
        assert_eq!(
            signature(
                &key,
                "msg_p5jXN8AQM9LWM0D4loKWxJek",
                1614265330,
                "{\"test\": 2432232314}",
            ),
            "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=",
        );
    }

    #[test]
    fn generated_secrets_are_prefixed_32_byte_keys() {
        let a = generate_secret();
        let b = generate_secret();
        assert!(a.starts_with(SECRET_PREFIX));
        assert_eq!(secret_key(&a).unwrap().len(), 32);
        assert_ne!(*a, *b);
    }

    #[test]
    fn secret_key_refuses_a_missing_prefix() {
        assert!(secret_key("MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw").is_none());
    }

    #[test]
    fn non_public_addresses_are_not_public() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["93.184.216.34", "2606:4700::1111", "100.128.0.1"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    fn check(url: &str, allow_private: bool) -> Result<(), TargetRefused> {
        check_target(&Url::parse(url).unwrap(), allow_private)
    }

    #[test]
    fn check_target_refuses_unsafe_urls() {
        assert_eq!(
            check("http://example.com", false),
            Err(TargetRefused::NotHttps)
        );
        assert_eq!(check("http://example.com", true), Ok(()));
        assert_eq!(
            check("ftp://example.com", true),
            Err(TargetRefused::NotHttps)
        );
        assert_eq!(
            check("https://u:p@example.com", true),
            Err(TargetRefused::Credentials)
        );
        assert_eq!(
            check("https://u@example.com", true),
            Err(TargetRefused::Credentials)
        );
        assert_eq!(
            check("https://example.com/#f", true),
            Err(TargetRefused::Fragment)
        );
        for url in [
            "https://127.0.0.1/",
            "https://[::1]/",
            "https://localhost/",
            "https://a.localhost/",
            "https://LOCALHOST./",
        ] {
            assert_eq!(check(url, false), Err(TargetRefused::NotPublic), "{url}");
            assert_eq!(check(url, true), Ok(()), "{url}");
        }
        assert_eq!(check("https://hooks.example.com/x", false), Ok(()));
    }

    #[test]
    fn next_state_follows_the_schedule() {
        assert_eq!(next_state(1, true), NextState::Delivered);
        assert_eq!(next_state(MAX_ATTEMPTS, true), NextState::Delivered);
        let delays: Vec<_> = (1..MAX_ATTEMPTS)
            .map(|n| match next_state(n, false) {
                NextState::Retry(d) => d.as_secs(),
                other => panic!("attempt {n}: {other:?}"),
            })
            .collect();
        assert_eq!(delays, RETRY_DELAYS_SECS);
        assert_eq!(next_state(MAX_ATTEMPTS, false), NextState::Failed);
        assert_eq!(next_state(0, false), NextState::Failed);
    }

    #[test]
    fn truncate_error_cuts_on_a_char_boundary() {
        let long = "é".repeat(600);
        let cut = truncate_error(&long);
        assert_eq!(cut.chars().count(), 500);
        assert_eq!(truncate_error("boom"), "boom");
        assert_eq!(truncate_error(""), "unknown error");
    }
}
