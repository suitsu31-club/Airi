//! The rules an application's settings follow, checked before they are
//! stored: [`check_spec`].

use crate::entities::db::application::Protocol;
use crate::entities::db::oidc_client::{ClientType, ConsentPolicy};
use crate::utils::proxy::is_canonical_host;
use base::Error;
use url::Url;
use uuid::Uuid;

/// The scopes an OIDC client may be allowed to request.
pub const SUPPORTED_SCOPES: &[&str] = &[
    "openid",
    "profile",
    "email",
    "groups",
    "roles",
    "offline_access",
];

/// Claim names the provider sets itself (registered JWT claims, the ID
/// token's and the standard OIDC claims): the groups and roles claims, and
/// extra claims added in code, never take one.
pub const RESERVED_CLAIM_NAMES: &[&str] = &[
    "iss",
    "sub",
    "aud",
    "exp",
    "iat",
    "nbf",
    "jti",
    "auth_time",
    "nonce",
    "acr",
    "amr",
    "azp",
    "sid",
    "at_hash",
    "c_hash",
    "events",
    "name",
    "given_name",
    "family_name",
    "middle_name",
    "nickname",
    "preferred_username",
    "profile",
    "picture",
    "website",
    "email",
    "email_verified",
    "gender",
    "birthdate",
    "zoneinfo",
    "locale",
    "phone_number",
    "phone_number_verified",
    "address",
    "updated_at",
];

/// The claim the groups are released under when none is given.
const DEFAULT_GROUPS_CLAIM: &str = "groups";
/// The claim the roles are released under when none is given.
const DEFAULT_ROLES_CLAIM: &str = "roles";
/// The longest claim name, in bytes.
const MAX_CLAIM_NAME_LEN: usize = 255;
/// The most groups a group filter lists.
const MAX_GROUP_FILTER: usize = 100;

/// The longest URL stored, in bytes.
const MAX_URL_LEN: usize = 2048;
/// The most redirect URIs of each kind.
const MAX_REDIRECT_URIS: usize = 20;
/// The most hosts a proxy application lists.
const MAX_PROXY_HOSTS: usize = 20;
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
    pub protocol: ProtocolSpec,
}

/// The settings of the protocol an application speaks.
#[derive(Debug, Clone)]
pub enum ProtocolSpec {
    Oidc(OidcClientSpec),
    Proxy(ProxySpec),
}

impl ProtocolSpec {
    /// The protocol these settings are for.
    pub const fn protocol(&self) -> Protocol {
        match self {
            Self::Oidc(_) => Protocol::Oidc,
            Self::Proxy(_) => Protocol::Proxy,
        }
    }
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
    /// `None`: `groups`.
    pub groups_claim: Option<String>,
    /// `None`: `roles`.
    pub roles_claim: Option<String>,
    /// Group IDs; only these groups are released. Empty: every group.
    pub group_filter: Vec<Uuid>,
    /// Whether the `profile` claims also go in the ID token.
    pub profile_in_id_token: bool,
    /// Where logout tokens are posted when a session ends.
    pub backchannel_logout_uri: Option<String>,
}

/// The settings of an application a reverse proxy protects.
#[derive(Debug, Clone)]
pub struct ProxySpec {
    /// As browsers send them in `Host`.
    pub hosts: Vec<String>,
}

/// Settings that follow every rule, ready to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedSpec {
    /// Trimmed.
    pub name: String,
    pub icon_url: Option<String>,
    pub launch_url: Option<String>,
    pub protocol: CheckedProtocol,
}

/// Protocol settings that follow every rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckedProtocol {
    Oidc(CheckedOidcClient),
    Proxy(CheckedProxy),
}

/// OIDC client settings that follow every rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedOidcClient {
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
    pub groups_claim: String,
    pub roles_claim: String,
    /// Sorted, distinct.
    pub group_filter: Vec<Uuid>,
    pub profile_in_id_token: bool,
    pub backchannel_logout_uri: Option<String>,
}

/// Proxy settings that follow every rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedProxy {
    /// Sorted, distinct.
    pub hosts: Vec<String>,
}

/// Check `spec`. An OIDC client is of `client_type`, which it needs, and
/// its access and ID tokens live at most `max_token_lifetime_secs`. Every
/// broken rule is `InvalidInput`:
///
/// - the name, trimmed, has 1–100 characters;
/// - the icon and launch URLs are absolute `https` URLs (`http` on a
///   loopback host) of at most 2048 bytes;
/// - OIDC: there are 1–20 distinct redirect URIs and at most 20 distinct
///   post-logout ones, each a URL of at most 2048 bytes without a fragment,
///   whose scheme is `https`, `http` on a loopback host, or, for a public
///   client only, a private-use scheme containing a `.` (RFC 8252 §7.1);
/// - OIDC: the allowed scopes include `openid` and are all supported;
/// - OIDC: access and ID token lifetimes are 60 s to
///   `max_token_lifetime_secs`, refresh token lifetimes 60 s to 365 days;
/// - OIDC: the groups and roles claim names (default `groups` and `roles`)
///   are 1–255 printable ASCII bytes without `"` or `\`, not one of
///   [`RESERVED_CLAIM_NAMES`], and differ;
/// - OIDC: the group filter, deduplicated, lists at most 100 groups;
/// - OIDC: the back-channel logout URI is an absolute URL of at most 2048
///   bytes without a fragment, `https` or `http` on a loopback host;
/// - proxy: there are 1–20 distinct hosts, each as browsers send it in
///   `Host` ([`is_canonical_host`]).
pub fn check_spec(
    spec: ApplicationSpec,
    client_type: Option<ClientType>,
    max_token_lifetime_secs: u32,
) -> Result<CheckedSpec, Error> {
    let name = spec.name.trim();
    if !(1..=100).contains(&name.chars().count()) {
        return Err(Error::InvalidInput);
    }
    for url in [&spec.icon_url, &spec.launch_url].into_iter().flatten() {
        check_web_url(url)?;
    }
    let protocol = match spec.protocol {
        ProtocolSpec::Oidc(oidc) => CheckedProtocol::Oidc(check_oidc(
            oidc,
            client_type.ok_or(Error::InvalidInput)?,
            max_token_lifetime_secs,
        )?),
        ProtocolSpec::Proxy(proxy) => CheckedProtocol::Proxy(check_proxy(proxy)?),
    };
    Ok(CheckedSpec {
        name: name.to_owned(),
        icon_url: spec.icon_url,
        launch_url: spec.launch_url,
        protocol,
    })
}

/// The OIDC rules of [`check_spec`].
fn check_oidc(
    oidc: OidcClientSpec,
    client_type: ClientType,
    max_token_lifetime_secs: u32,
) -> Result<CheckedOidcClient, Error> {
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
    let groups_claim = claim_name(oidc.groups_claim, DEFAULT_GROUPS_CLAIM)?;
    let roles_claim = claim_name(oidc.roles_claim, DEFAULT_ROLES_CLAIM)?;
    if groups_claim == roles_claim {
        return Err(Error::InvalidInput);
    }
    let mut group_filter = oidc.group_filter;
    group_filter.sort_unstable();
    group_filter.dedup();
    if group_filter.len() > MAX_GROUP_FILTER {
        return Err(Error::InvalidInput);
    }
    if let Some(uri) = &oidc.backchannel_logout_uri {
        check_backchannel_logout_uri(uri)?;
    }
    Ok(CheckedOidcClient {
        redirect_uris: oidc.redirect_uris,
        post_logout_redirect_uris: oidc.post_logout_redirect_uris,
        allowed_scopes,
        access_token_lifetime_secs: access,
        id_token_lifetime_secs: id,
        refresh_token_lifetime_secs: refresh,
        consent_policy: oidc.consent_policy,
        groups_claim,
        roles_claim,
        group_filter,
        profile_in_id_token: oidc.profile_in_id_token,
        backchannel_logout_uri: oidc.backchannel_logout_uri,
    })
}

/// The proxy rules of [`check_spec`].
fn check_proxy(proxy: ProxySpec) -> Result<CheckedProxy, Error> {
    let mut hosts = proxy.hosts;
    if !(1..=MAX_PROXY_HOSTS).contains(&hosts.len())
        || !hosts.iter().all(|host| is_canonical_host(host))
    {
        return Err(Error::InvalidInput);
    }
    hosts.sort_unstable();
    let count = hosts.len();
    hosts.dedup();
    if hosts.len() != count {
        return Err(Error::InvalidInput);
    }
    Ok(CheckedProxy { hosts })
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

/// `given`, or `default` if `None`; `InvalidInput` unless 1–255 printable
/// ASCII bytes without `"` or `\`, and not reserved.
fn claim_name(given: Option<String>, default: &str) -> Result<String, Error> {
    let Some(name) = given else {
        return Ok(default.to_owned());
    };
    let valid = (1..=MAX_CLAIM_NAME_LEN).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && byte != b'"' && byte != b'\\')
        && !RESERVED_CLAIM_NAMES.contains(&name.as_str());
    if valid {
        Ok(name)
    } else {
        Err(Error::InvalidInput)
    }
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

/// A back-channel logout URI: absolute, [`is_web`], at most 2048 bytes, no
/// fragment.
fn check_backchannel_logout_uri(text: &str) -> Result<(), Error> {
    if text.len() > MAX_URL_LEN {
        return Err(Error::InvalidInput);
    }
    let url = Url::parse(text).map_err(|_| Error::InvalidInput)?;
    if is_web(&url) && url.fragment().is_none() {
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

    /// An OIDC application's settings, flat for the tests.
    struct Oidc {
        name: String,
        icon_url: Option<String>,
        launch_url: Option<String>,
        oidc: OidcClientSpec,
    }

    fn spec() -> Oidc {
        Oidc {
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
                groups_claim: None,
                roles_claim: None,
                group_filter: Vec::new(),
                profile_in_id_token: false,
                backchannel_logout_uri: None,
            },
        }
    }

    fn with_redirect(uri: &str) -> Oidc {
        let mut spec = spec();
        spec.oidc.redirect_uris = vec![uri.to_owned()];
        spec
    }

    /// A checked OIDC application: its name, and its client's settings.
    struct Checked {
        name: String,
        client: CheckedOidcClient,
    }

    impl std::ops::Deref for Checked {
        type Target = CheckedOidcClient;

        fn deref(&self) -> &CheckedOidcClient {
            &self.client
        }
    }

    fn check_with_max(spec: Oidc, client_type: ClientType, max: u32) -> Result<Checked, Error> {
        let spec = ApplicationSpec {
            name: spec.name,
            icon_url: spec.icon_url,
            launch_url: spec.launch_url,
            protocol: ProtocolSpec::Oidc(spec.oidc),
        };
        let checked = check_spec(spec, Some(client_type), max)?;
        let CheckedProtocol::Oidc(client) = checked.protocol else {
            unreachable!("an OIDC spec checks as OIDC")
        };
        Ok(Checked {
            name: checked.name,
            client,
        })
    }

    fn check(spec: Oidc, client_type: ClientType) -> Result<Checked, Error> {
        check_with_max(spec, client_type, 86_400)
    }

    fn proxy(hosts: &[&str]) -> Result<Vec<String>, Error> {
        let spec = ApplicationSpec {
            name: "Grafana".to_owned(),
            icon_url: None,
            launch_url: None,
            protocol: ProtocolSpec::Proxy(ProxySpec {
                hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
            }),
        };
        match check_spec(spec, None, 86_400)?.protocol {
            CheckedProtocol::Proxy(proxy) => Ok(proxy.hosts),
            CheckedProtocol::Oidc(_) => unreachable!("a proxy spec checks as proxy"),
        }
    }

    #[test]
    fn proxy_hosts_are_sorted_distinct_canonical_and_counted() {
        assert_eq!(
            proxy(&["b.example.com", "a.example.com:8443"]).unwrap(),
            ["a.example.com:8443", "b.example.com"]
        );
        assert!(proxy(&[]).is_err());
        assert!(proxy(&["a.example.com", "a.example.com"]).is_err());
        assert!(proxy(&["A.example.com"]).is_err());
        assert!(proxy(&["a.example.com:443"]).is_err());
        let many: Vec<String> = (0..21).map(|i| format!("h{i}.example.com")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert!(proxy(&many).is_err());
    }

    #[test]
    fn an_oidc_spec_needs_a_client_type() {
        let spec = spec();
        let spec = ApplicationSpec {
            name: spec.name,
            icon_url: spec.icon_url,
            launch_url: spec.launch_url,
            protocol: ProtocolSpec::Oidc(spec.oidc),
        };
        assert!(check_spec(spec, None, 86_400).is_err());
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
        assert!(check_with_max(lower_max, ClientType::Public, 1800).is_err());
    }

    #[test]
    fn claim_names_take_defaults_and_refuse_reserved_or_equal_names() {
        let checked = check(spec(), ClientType::Public).unwrap();
        assert_eq!(checked.groups_claim, "groups");
        assert_eq!(checked.roles_claim, "roles");
        let mut reserved = spec();
        reserved.oidc.groups_claim = Some("email".to_owned());
        assert!(check(reserved, ClientType::Public).is_err());
        let mut equal = spec();
        equal.oidc.roles_claim = Some("groups".to_owned());
        assert!(check(equal, ClientType::Public).is_err());
        let mut quoted = spec();
        quoted.oidc.groups_claim = Some("te\"ams".to_owned());
        assert!(check(quoted, ClientType::Public).is_err());
        let mut renamed = spec();
        renamed.oidc.groups_claim = Some("teams".to_owned());
        assert_eq!(
            check(renamed, ClientType::Public).unwrap().groups_claim,
            "teams"
        );
    }

    #[test]
    fn the_group_filter_is_deduplicated_and_counted() {
        let first = Uuid::from_u128(1);
        let second = Uuid::from_u128(2);
        let mut twice = spec();
        twice.oidc.group_filter = vec![second, first, second];
        assert_eq!(
            check(twice, ClientType::Public).unwrap().group_filter,
            [first, second]
        );
        let mut many = spec();
        many.oidc.group_filter = (0..101).map(Uuid::from_u128).collect();
        assert!(check(many, ClientType::Public).is_err());
    }

    #[test]
    fn the_backchannel_logout_uri_is_a_web_url_without_a_fragment() {
        let with_uri = |uri: &str| {
            let mut spec = spec();
            spec.oidc.backchannel_logout_uri = Some(uri.to_owned());
            check(spec, ClientType::Confidential)
        };
        assert!(with_uri("https://rp.example/logout").is_ok());
        assert!(with_uri("http://rp.example/x").is_err());
        assert!(with_uri("https://rp.example/logout#frag").is_err());
        assert!(with_uri("/logout").is_err());
    }
}
