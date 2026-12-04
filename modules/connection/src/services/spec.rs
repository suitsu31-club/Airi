//! The rules an application's settings follow, checked before they are
//! stored: [`check_spec`].

use crate::entities::db::oidc_client::{ClientType, ConsentPolicy};
use base::Error;
use url::Url;

/// The scopes an OIDC client may be allowed to request.
pub const SUPPORTED_SCOPES: &[&str] = &["openid", "profile", "email", "offline_access"];

/// The longest URL stored, in bytes.
const MAX_URL_LEN: usize = 2048;
/// The most redirect URIs of each kind.
const MAX_REDIRECT_URIS: usize = 20;
/// The shortest token lifetime, in seconds.
const MIN_LIFETIME_SECS: u32 = 60;
/// The longest refresh token lifetime, in seconds (365 days).
const MAX_REFRESH_LIFETIME_SECS: u32 = 31_536_000;

const DEFAULT_ACCESS_LIFETIME_SECS: u32 = 3600;
const DEFAULT_ID_LIFETIME_SECS: u32 = 3600;
/// 30 days.
const DEFAULT_REFRESH_LIFETIME_SECS: u32 = 2_592_000;

/// An application's settings, as an administrator gives them.
#[derive(Debug, Clone)]
pub struct ApplicationSpec {
    pub name: String,
    pub icon_url: Option<String>,
    pub launch_url: Option<String>,
    pub oidc: OidcClientSpec,
}

/// An OIDC client's settings, as an administrator gives them. A lifetime
/// left `None` takes its default.
#[derive(Debug, Clone)]
pub struct OidcClientSpec {
    pub redirect_uris: Vec<String>,
    pub post_logout_redirect_uris: Vec<String>,
    pub allowed_scopes: Vec<String>,
    pub access_token_lifetime_secs: Option<u32>,
    pub id_token_lifetime_secs: Option<u32>,
    pub refresh_token_lifetime_secs: Option<u32>,
    pub consent_policy: ConsentPolicy,
}

/// Settings that follow every rule, ready to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedSpec {
    /// Trimmed.
    pub name: String,
    pub icon_url: Option<String>,
    pub launch_url: Option<String>,
    /// As given.
    pub redirect_uris: Vec<String>,
    /// As given.
    pub post_logout_redirect_uris: Vec<String>,
    /// Deduplicated and sorted.
    pub allowed_scopes: Vec<String>,
    pub access_token_lifetime_secs: i32,
    pub id_token_lifetime_secs: i32,
    pub refresh_token_lifetime_secs: i32,
    pub consent_policy: ConsentPolicy,
}

/// Check `spec` for a client of `client_type`, whose access and ID tokens
/// live at most `max_token_lifetime_secs`. Every broken rule is
/// `InvalidInput`:
///
/// - the name, trimmed, has 1–100 characters;
/// - the icon and launch URLs are absolute `https` URLs (`http` on a
///   loopback host) of at most 2048 bytes;
/// - there are 1–20 distinct redirect URIs and at most 20 distinct
///   post-logout ones, each a URL of at most 2048 bytes without a fragment,
///   whose scheme is `https`, `http` on a loopback host, or, for a public
///   client only, a private-use scheme containing a `.` (RFC 8252 §7.1);
/// - the allowed scopes include `openid` and are all supported;
/// - access and ID token lifetimes are 60 s to `max_token_lifetime_secs`,
///   refresh token lifetimes 60 s to 365 days.
pub fn check_spec(
    spec: ApplicationSpec,
    client_type: ClientType,
    max_token_lifetime_secs: u32,
) -> Result<CheckedSpec, Error> {
    let name = spec.name.trim();
    if !(1..=100).contains(&name.chars().count()) {
        return Err(Error::InvalidInput);
    }
    for url in [&spec.icon_url, &spec.launch_url].into_iter().flatten() {
        check_web_url(url)?;
    }
    let oidc = spec.oidc;
    check_redirect_uris(&oidc.redirect_uris, client_type, 1)?;
    check_redirect_uris(&oidc.post_logout_redirect_uris, client_type, 0)?;
    let allowed_scopes = normalize_scopes(oidc.allowed_scopes);
    if !allowed_scopes.iter().any(|scope| scope == "openid")
        || !allowed_scopes
            .iter()
            .all(|scope| SUPPORTED_SCOPES.contains(&scope.as_str()))
    {
        return Err(Error::InvalidInput);
    }
    let access = lifetime(
        oidc.access_token_lifetime_secs,
        DEFAULT_ACCESS_LIFETIME_SECS,
        max_token_lifetime_secs,
    )?;
    let id = lifetime(
        oidc.id_token_lifetime_secs,
        DEFAULT_ID_LIFETIME_SECS,
        max_token_lifetime_secs,
    )?;
    let refresh = lifetime(
        oidc.refresh_token_lifetime_secs,
        DEFAULT_REFRESH_LIFETIME_SECS,
        MAX_REFRESH_LIFETIME_SECS,
    )?;
    Ok(CheckedSpec {
        name: name.to_owned(),
        icon_url: spec.icon_url,
        launch_url: spec.launch_url,
        redirect_uris: oidc.redirect_uris,
        post_logout_redirect_uris: oidc.post_logout_redirect_uris,
        allowed_scopes,
        access_token_lifetime_secs: access,
        id_token_lifetime_secs: id,
        refresh_token_lifetime_secs: refresh,
        consent_policy: oidc.consent_policy,
    })
}

/// Deduplicated and sorted.
fn normalize_scopes(mut scopes: Vec<String>) -> Vec<String> {
    scopes.sort_unstable();
    scopes.dedup();
    scopes
}

/// `given`, or `default` if `None`, as stored; `InvalidInput` outside
/// 60 s to `max`.
fn lifetime(given: Option<u32>, default: u32, max: u32) -> Result<i32, Error> {
    let secs = given.unwrap_or(default);
    if !(MIN_LIFETIME_SECS..=max).contains(&secs) {
        return Err(Error::InvalidInput);
    }
    i32::try_from(secs).map_err(|_| Error::InvalidInput)
}

/// Whether `url`'s host is `localhost`, `127.0.0.1` or `[::1]`.
fn is_loopback(url: &Url) -> bool {
    matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
}

/// Whether `url` is `https`, or `http` on a loopback host.
fn is_web(url: &Url) -> bool {
    match url.scheme() {
        "https" => true,
        "http" => is_loopback(url),
        _ => false,
    }
}

/// An icon or launch URL: absolute, [`is_web`], at most 2048 bytes.
fn check_web_url(text: &str) -> Result<(), Error> {
    if text.len() > MAX_URL_LEN {
        return Err(Error::InvalidInput);
    }
    let url = Url::parse(text).map_err(|_| Error::InvalidInput)?;
    if is_web(&url) {
        Ok(())
    } else {
        Err(Error::InvalidInput)
    }
}

/// At least `min` and at most 20 distinct redirect URIs, each valid for a
/// client of `client_type`.
fn check_redirect_uris(uris: &[String], client_type: ClientType, min: usize) -> Result<(), Error> {
    if !(min..=MAX_REDIRECT_URIS).contains(&uris.len()) {
        return Err(Error::InvalidInput);
    }
    for (index, uri) in uris.iter().enumerate() {
        if uris[..index].contains(uri) {
            return Err(Error::InvalidInput);
        }
        check_redirect_uri(uri, client_type)?;
    }
    Ok(())
}

fn check_redirect_uri(text: &str, client_type: ClientType) -> Result<(), Error> {
    if text.len() > MAX_URL_LEN {
        return Err(Error::InvalidInput);
    }
    let url = Url::parse(text).map_err(|_| Error::InvalidInput)?;
    if url.fragment().is_some() {
        return Err(Error::InvalidInput);
    }
    let private_use = client_type == ClientType::Public
        && !matches!(url.scheme(), "http" | "https")
        && url.scheme().contains('.');
    if is_web(&url) || private_use {
        Ok(())
    } else {
        Err(Error::InvalidInput)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> ApplicationSpec {
        ApplicationSpec {
            name: "  Wiki ".to_owned(),
            icon_url: Some("https://wiki.example/icon.png".to_owned()),
            launch_url: Some("http://localhost:3000/".to_owned()),
            oidc: OidcClientSpec {
                redirect_uris: vec!["https://wiki.example/cb".to_owned()],
                post_logout_redirect_uris: Vec::new(),
                allowed_scopes: vec!["openid".to_owned()],
                access_token_lifetime_secs: None,
                id_token_lifetime_secs: None,
                refresh_token_lifetime_secs: None,
                consent_policy: ConsentPolicy::Explicit,
            },
        }
    }

    fn with_redirect(uri: &str) -> ApplicationSpec {
        let mut spec = spec();
        spec.oidc.redirect_uris = vec![uri.to_owned()];
        spec
    }

    fn check(spec: ApplicationSpec, client_type: ClientType) -> Result<CheckedSpec, Error> {
        check_spec(spec, client_type, 86_400)
    }

    #[test]
    fn a_valid_spec_is_trimmed_and_takes_default_lifetimes() {
        let checked = check(spec(), ClientType::Confidential).unwrap();
        assert_eq!(checked.name, "Wiki");
        assert_eq!(checked.access_token_lifetime_secs, 3600);
        assert_eq!(checked.id_token_lifetime_secs, 3600);
        assert_eq!(checked.refresh_token_lifetime_secs, 2_592_000);
    }

    #[test]
    fn a_blank_or_long_name_is_refused() {
        let mut blank = spec();
        blank.name = "   ".to_owned();
        assert!(check(blank, ClientType::Public).is_err());
        let mut long = spec();
        long.name = "x".repeat(101);
        assert!(check(long, ClientType::Public).is_err());
    }

    #[test]
    fn http_is_only_for_loopback_hosts() {
        assert!(
            check(
                with_redirect("http://rp.example/cb"),
                ClientType::Confidential
            )
            .is_err()
        );
        for uri in [
            "http://localhost:8080/cb",
            "http://127.0.0.1/cb",
            "http://[::1]:9000/cb",
        ] {
            assert!(
                check(with_redirect(uri), ClientType::Confidential).is_ok(),
                "{uri}"
            );
        }
        let mut icon = spec();
        icon.icon_url = Some("http://cdn.example/icon.png".to_owned());
        assert!(check(icon, ClientType::Public).is_err());
    }

    #[test]
    fn a_private_use_scheme_is_only_for_public_clients() {
        let uri = "com.example.app:/oauth/cb";
        assert!(check(with_redirect(uri), ClientType::Public).is_ok());
        assert!(check(with_redirect(uri), ClientType::Confidential).is_err());
        // Without a `.`, it is not a reverse domain name.
        assert!(check(with_redirect("myapp:/cb"), ClientType::Public).is_err());
    }

    #[test]
    fn a_fragment_is_refused() {
        assert!(check(with_redirect("https://rp.example/cb#x"), ClientType::Public).is_err());
    }

    #[test]
    fn redirect_uris_are_distinct_and_counted() {
        let mut twice = spec();
        twice.oidc.redirect_uris = vec!["https://a.example/cb".to_owned(); 2];
        assert!(check(twice, ClientType::Public).is_err());
        let mut none = spec();
        none.oidc.redirect_uris = Vec::new();
        assert!(check(none, ClientType::Public).is_err());
        let mut logout_twice = spec();
        logout_twice.oidc.post_logout_redirect_uris = vec!["https://a.example/".to_owned(); 2];
        assert!(check(logout_twice, ClientType::Public).is_err());
        let mut many = spec();
        many.oidc.redirect_uris = (0..21).map(|i| format!("https://a.example/{i}")).collect();
        assert!(check(many, ClientType::Public).is_err());
    }

    #[test]
    fn scopes_need_openid_and_must_be_supported() {
        let mut without_openid = spec();
        without_openid.oidc.allowed_scopes = vec!["profile".to_owned()];
        assert!(check(without_openid, ClientType::Public).is_err());
        let mut address = spec();
        address.oidc.allowed_scopes = vec!["openid".to_owned(), "address".to_owned()];
        assert!(check(address, ClientType::Public).is_err());
    }

    #[test]
    fn scopes_are_deduplicated_and_sorted() {
        let mut scopes = spec();
        scopes.oidc.allowed_scopes = ["profile", "openid", "email", "profile"]
            .map(str::to_owned)
            .to_vec();
        let checked = check(scopes, ClientType::Public).unwrap();
        assert_eq!(checked.allowed_scopes, ["email", "openid", "profile"]);
    }

    #[test]
    fn lifetimes_stay_within_their_bounds() {
        let mut long = spec();
        long.oidc.access_token_lifetime_secs = Some(86_401);
        assert!(check(long, ClientType::Public).is_err());
        let mut at_max = spec();
        at_max.oidc.id_token_lifetime_secs = Some(86_400);
        assert!(check(at_max, ClientType::Public).is_ok());
        let mut short = spec();
        short.oidc.refresh_token_lifetime_secs = Some(59);
        assert!(check(short, ClientType::Public).is_err());
        let mut lower_max = spec();
        lower_max.oidc.access_token_lifetime_secs = Some(3600);
        assert!(check_spec(lower_max, ClientType::Public, 1800).is_err());
    }
}
