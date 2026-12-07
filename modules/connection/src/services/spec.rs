//! The rules an application's settings follow, checked before they are
//! stored: [`check_spec`].

use crate::entities::db::application::Protocol;
use crate::entities::db::oidc_client::{ClientType, ConsentPolicy};
use crate::entities::db::saml_attribute::{AttributeNameFormat, ClaimSource};
use crate::entities::db::saml_service_provider::{NameIdFormat, SloBinding};
use crate::utils::proxy::is_canonical_host;
use crate::utils::saml::certificate_der;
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
/// The most assertion consumer service URLs a SAML service provider lists.
const MAX_ACS_URLS: usize = 20;
/// The most attributes released to a SAML service provider.
const MAX_SAML_ATTRIBUTES: usize = 32;
/// The longest SAML attribute name, in bytes.
const MAX_ATTRIBUTE_NAME_LEN: usize = 255;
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
    Saml(SamlSpec),
}

impl ProtocolSpec {
    /// The protocol these settings are for.
    pub const fn protocol(&self) -> Protocol {
        match self {
            Self::Oidc(_) => Protocol::Oidc,
            Self::Proxy(_) => Protocol::Proxy,
            Self::Saml(_) => Protocol::Saml,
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
    /// `None`: true. Only a confidential client may turn it off.
    pub require_pkce: Option<bool>,
}

/// The settings of an application a reverse proxy protects.
#[derive(Debug, Clone)]
pub struct ProxySpec {
    /// As browsers send them in `Host`.
    pub hosts: Vec<String>,
}

/// A SAML 2.0 service provider's settings, as an administrator gives them.
#[derive(Debug, Clone)]
pub struct SamlSpec {
    /// The SP's entityID.
    pub entity_id: String,
    /// HTTP-POST assertion consumer service URLs; the first is the default.
    pub acs_urls: Vec<String>,
    pub name_id_format: NameIdFormat,
    pub attributes: Vec<SamlAttributeSpec>,
    /// The SP's signing certificate: PEM or bare base64 DER.
    pub sp_certificate: Option<String>,
    /// Where logout responses go; `None`: the SP can't sign members out
    /// here.
    pub slo_url: Option<String>,
    /// The binding `slo_url` takes.
    pub slo_binding: SloBinding,
}

/// An attribute released to a SAML service provider, as an administrator
/// gives it.
#[derive(Debug, Clone)]
pub struct SamlAttributeSpec {
    pub name: String,
    pub name_format: AttributeNameFormat,
    /// The claim it carries, by name ([`ClaimSource`]).
    pub source: String,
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
    Saml(CheckedSaml),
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
    pub require_pkce: bool,
}

/// Proxy settings that follow every rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedProxy {
    /// Sorted, distinct.
    pub hosts: Vec<String>,
}

/// SAML service provider settings that follow every rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedSaml {
    pub entity_id: String,
    /// As given.
    pub acs_urls: Vec<String>,
    pub name_id_format: NameIdFormat,
    /// Sorted by name, distinct.
    pub attributes: Vec<CheckedSamlAttribute>,
    /// DER.
    pub sp_certificate: Option<Vec<u8>>,
    pub slo_url: Option<String>,
    pub slo_binding: SloBinding,
}

/// A SAML attribute that follows every rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedSamlAttribute {
    pub name: String,
    pub name_format: AttributeNameFormat,
    pub source: ClaimSource,
}

/// Check `spec`. An OIDC client is of `client_type`, which it needs, and
/// its access and ID tokens live at most `max_token_lifetime_secs`; other
/// protocols ignore `client_type`. Every broken rule is `InvalidInput`:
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
/// - OIDC: only a confidential client may turn `require_pkce` off;
/// - proxy: there are 1–20 distinct hosts, each as browsers send it in
///   `Host` ([`is_canonical_host`]);
/// - SAML: the entity ID is an absolute URI of at most 1024 characters
///   with collapsed whitespace;
/// - SAML: there are 1–20 distinct assertion consumer service URLs, each
///   an absolute URL of at most 2048 bytes without a fragment, `https` or
///   `http` on a loopback host;
/// - SAML: at most 32 attributes, with distinct names of 1–255 printable
///   ASCII bytes, each carrying a known claim ([`ClaimSource`]); a name
///   in the `basic` format is an XML name: it starts with an ASCII letter,
///   `_` or `:` and goes on with ASCII letters, digits, `.`, `-`, `_` and
///   `:`;
/// - SAML: the SP certificate, if any, is one X.509 certificate in PEM or
///   bare base64;
/// - SAML: the single logout URL, if any, is an absolute URL of at most
///   2048 bytes without a fragment, `https` or `http` on a loopback host.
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
        ProtocolSpec::Saml(saml) => CheckedProtocol::Saml(check_saml(saml)?),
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
        check_web_endpoint(uri)?;
    }
    let require_pkce = oidc.require_pkce.unwrap_or(true);
    if !require_pkce && client_type == ClientType::Public {
        return Err(Error::InvalidInput);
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
        require_pkce,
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

/// The SAML rules of [`check_spec`].
fn check_saml(saml: SamlSpec) -> Result<CheckedSaml, Error> {
    saml_rs::EntityId::try_new(saml.entity_id.clone()).map_err(|_| Error::InvalidInput)?;
    if !(1..=MAX_ACS_URLS).contains(&saml.acs_urls.len()) {
        return Err(Error::InvalidInput);
    }
    for (index, url) in saml.acs_urls.iter().enumerate() {
        if saml.acs_urls[..index].contains(url) {
            return Err(Error::InvalidInput);
        }
        check_web_endpoint(url)?;
    }
    if let Some(url) = &saml.slo_url {
        check_web_endpoint(url)?;
    }
    if saml.attributes.len() > MAX_SAML_ATTRIBUTES {
        return Err(Error::InvalidInput);
    }
    let mut attributes = saml
        .attributes
        .into_iter()
        .map(|attribute| {
            let valid_name = (1..=MAX_ATTRIBUTE_NAME_LEN).contains(&attribute.name.len())
                && attribute.name.bytes().all(|byte| byte.is_ascii_graphic())
                && (attribute.name_format != AttributeNameFormat::Basic
                    || is_basic_attribute_name(&attribute.name));
            match (valid_name, ClaimSource::from_text(&attribute.source)) {
                (true, Some(source)) => Ok(CheckedSamlAttribute {
                    name: attribute.name,
                    name_format: attribute.name_format,
                    source,
                }),
                _ => Err(Error::InvalidInput),
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    attributes.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    if attributes
        .windows(2)
        .any(|pair| matches!(pair, [a, b] if a.name == b.name))
    {
        return Err(Error::InvalidInput);
    }
    let sp_certificate = saml
        .sp_certificate
        .as_deref()
        .map(certificate_der)
        .transpose()?;
    Ok(CheckedSaml {
        entity_id: saml.entity_id,
        acs_urls: saml.acs_urls,
        name_id_format: saml.name_id_format,
        attributes,
        sp_certificate,
        slo_url: saml.slo_url,
        slo_binding: saml.slo_binding,
    })
}

/// Whether `name` can be written as a `basic` attribute name: an XML name
/// in ASCII, which starts with a letter, `_` or `:` and goes on with
/// letters, digits, `.`, `-`, `_` and `:`.
fn is_basic_attribute_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || matches!(first, b'_' | b':'))
        && bytes
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':'))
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

/// An endpoint the provider sends to (a back-channel logout URI, an
/// assertion consumer service): absolute, [`is_web`], at most 2048 bytes,
/// no fragment.
fn check_web_endpoint(text: &str) -> Result<(), Error> {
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
                require_pkce: None,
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
            _ => unreachable!("a proxy spec checks as proxy"),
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

    fn saml_spec() -> SamlSpec {
        SamlSpec {
            entity_id: "https://sp.example.com/metadata".to_owned(),
            acs_urls: vec!["https://sp.example.com/acs".to_owned()],
            name_id_format: NameIdFormat::Persistent,
            attributes: vec![
                SamlAttributeSpec {
                    name: "urn:oid:0.9.2342.19200300.100.1.3".to_owned(),
                    name_format: AttributeNameFormat::Uri,
                    source: "email".to_owned(),
                },
                SamlAttributeSpec {
                    name: "displayName".to_owned(),
                    name_format: AttributeNameFormat::Unspecified,
                    source: "name".to_owned(),
                },
            ],
            sp_certificate: None,
            slo_url: None,
            slo_binding: SloBinding::Redirect,
        }
    }

    fn saml(spec: SamlSpec) -> Result<CheckedSaml, Error> {
        let spec = ApplicationSpec {
            name: "Wiki".to_owned(),
            icon_url: None,
            launch_url: None,
            protocol: ProtocolSpec::Saml(spec),
        };
        match check_spec(spec, Some(ClientType::Public), 86_400)?.protocol {
            CheckedProtocol::Saml(saml) => Ok(saml),
            _ => unreachable!("a SAML spec checks as SAML"),
        }
    }

    fn with_acs_urls(urls: &[&str]) -> SamlSpec {
        SamlSpec {
            acs_urls: urls.iter().map(|url| (*url).to_owned()).collect(),
            ..saml_spec()
        }
    }

    fn with_attribute(name: &str, source: &str) -> SamlSpec {
        let mut spec = saml_spec();
        spec.attributes.push(SamlAttributeSpec {
            name: name.to_owned(),
            name_format: AttributeNameFormat::Basic,
            source: source.to_owned(),
        });
        spec
    }

    #[test]
    fn a_slo_url_is_a_web_endpoint() {
        let with_slo_url = |url: &str| {
            saml(SamlSpec {
                slo_url: Some(url.to_owned()),
                slo_binding: SloBinding::Post,
                ..saml_spec()
            })
        };
        let checked = with_slo_url("https://sp.example.com/slo").unwrap();
        assert_eq!(
            checked.slo_url.as_deref(),
            Some("https://sp.example.com/slo")
        );
        assert_eq!(checked.slo_binding, SloBinding::Post);
        assert!(with_slo_url("https://sp.example.com/slo#x").is_err());
        assert!(with_slo_url("http://sp.example.com/slo").is_err());
    }

    #[test]
    fn a_basic_attribute_name_is_an_xml_name() {
        let named = |name_format| {
            let mut spec = saml_spec();
            spec.attributes.push(SamlAttributeSpec {
                name: "1bad".to_owned(),
                name_format,
                source: "sub".to_owned(),
            });
            saml(spec)
        };
        assert!(named(AttributeNameFormat::Basic).is_err());
        assert!(named(AttributeNameFormat::Uri).is_ok());
    }

    #[test]
    fn a_valid_saml_spec_passes_with_sorted_attributes() {
        let der = crate::utils::saml::self_signed_certificate(
            &crate::utils::signing_key::generate_rsa_key().unwrap(),
            time::macros::datetime!(2026-12-01 00:00),
        )
        .unwrap()
        .0;
        let checked = saml(SamlSpec {
            sp_certificate: Some(crate::utils::saml::certificate_pem(&der)),
            ..saml_spec()
        })
        .unwrap();
        assert_eq!(checked.entity_id, "https://sp.example.com/metadata");
        assert_eq!(checked.acs_urls, ["https://sp.example.com/acs"]);
        let names: Vec<&str> = checked.attributes.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["displayName", "urn:oid:0.9.2342.19200300.100.1.3"]);
        assert_eq!(checked.attributes[1].source, ClaimSource::Email);
        assert_eq!(checked.sp_certificate, Some(der));
    }

    #[test]
    fn a_saml_entity_id_is_an_absolute_uri_of_at_most_1024_characters() {
        let with_entity_id = |entity_id: String| {
            saml(SamlSpec {
                entity_id,
                ..saml_spec()
            })
        };
        assert!(with_entity_id("sp".to_owned()).is_err());
        assert!(with_entity_id(format!("urn:{}", "x".repeat(1020))).is_ok());
        assert!(with_entity_id(format!("urn:{}", "x".repeat(1021))).is_err());
    }

    #[test]
    fn acs_urls_are_distinct_counted_web_endpoints() {
        assert!(saml(with_acs_urls(&["http://sp.example/acs"])).is_err());
        assert!(saml(with_acs_urls(&["http://localhost:8080/acs"])).is_ok());
        assert!(saml(with_acs_urls(&["https://sp.example/acs#x"])).is_err());
        assert!(saml(with_acs_urls(&["https://sp.example/acs"; 2])).is_err());
        assert!(saml(with_acs_urls(&[])).is_err());
        let many: Vec<String> = (0..21).map(|i| format!("https://sp.example/{i}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert!(saml(with_acs_urls(&many)).is_err());
        assert!(saml(with_acs_urls(&many[..20])).is_ok());
    }

    #[test]
    fn saml_attributes_carry_known_claims_under_distinct_printable_names() {
        assert!(saml(with_attribute("addr", "address")).is_err());
        assert!(saml(with_attribute("displayName", "sub")).is_err());
        assert!(saml(with_attribute("display name", "sub")).is_err());
        assert!(saml(with_attribute("", "sub")).is_err());
        assert!(saml(with_attribute("uid", "sub")).is_ok());
        let mut many = saml_spec();
        many.attributes = (0..33)
            .map(|i| SamlAttributeSpec {
                name: format!("a{i}"),
                name_format: AttributeNameFormat::Basic,
                source: "sub".to_owned(),
            })
            .collect();
        assert!(saml(many).is_err());
    }

    #[test]
    fn a_bad_sp_certificate_is_refused() {
        let spec = SamlSpec {
            sp_certificate: Some("-----BEGIN CERTIFICATE-----\nAAAA\n".to_owned()),
            ..saml_spec()
        };
        assert!(matches!(saml(spec), Err(Error::InvalidInput)));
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
    fn only_a_confidential_client_may_skip_pkce() {
        assert!(check(spec(), ClientType::Public).unwrap().require_pkce);
        let mut required = spec();
        required.oidc.require_pkce = Some(true);
        assert!(check(required, ClientType::Public).unwrap().require_pkce);
        let exempt = || {
            let mut spec = spec();
            spec.oidc.require_pkce = Some(false);
            spec
        };
        assert!(
            !check(exempt(), ClientType::Confidential)
                .unwrap()
                .require_pkce
        );
        assert!(check(exempt(), ClientType::Public).is_err());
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
