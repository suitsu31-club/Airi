//! The rules of an authorization request (RFC 6749 §4.1, OpenID Connect
//! Core §3.1.2), as pure functions.
//!
//! A request is checked in two stages. Until the client and its redirect
//! URI are known to match ([`client_id`], [`registered_redirect_uri`]),
//! nothing may go to the redirect URI: errors are shown on the error page
//! ([`ErrorPage`]). Every later error ([`validate`]) goes back to the client
//! ([`ClientError`]).

use crate::entities::db::application::ApplicationId;
use crate::entities::db::oidc_client::{ConsentPolicy, OidcClientEntity};
use crate::entities::redis::authorization::RequestState;
use anyhow::anyhow;
use base::Error;
use rebac::AuthMethod;
use std::collections::HashMap;
use url::Url;
use uuid::Uuid;

/// The longest `state`, `nonce` and `login_hint`, in bytes.
const MAX_STATE_LEN: usize = 2048;
const MAX_NONCE_LEN: usize = 512;
const MAX_LOGIN_HINT_LEN: usize = 256;

/// A request's parameters by name, each with every value it was sent with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Params(HashMap<String, Vec<String>>);

/// The parameters of `pairs`. A parameter sent with an empty value counts
/// as absent (RFC 6749 §3.1).
pub fn parse_params(pairs: Vec<(String, String)>) -> Params {
    let mut params: HashMap<String, Vec<String>> = HashMap::new();
    for (name, value) in pairs {
        if !value.is_empty() {
            params.entry(name).or_default().push(value);
        }
    }
    Params(params)
}

impl Params {
    /// Every value of `name`.
    fn values(&self, name: &str) -> &[String] {
        self.0.get(name).map_or(&[], Vec::as_slice)
    }

    /// The value of `name` when it was sent exactly once.
    pub fn single(&self, name: &str) -> Option<&str> {
        match self.values(name) {
            [value] => Some(value),
            _ => None,
        }
    }

    /// Whether any parameter was sent more than once.
    pub fn has_repeats(&self) -> bool {
        self.0.values().any(|values| values.len() > 1)
    }

    fn present(&self, name: &str) -> bool {
        !self.values(name).is_empty()
    }

    fn repeated(&self, name: &str) -> bool {
        self.values(name).len() > 1
    }
}

/// Why a request is shown the error page instead of going back to the
/// client: the redirect URI can't be trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorPage {
    /// No application or OIDC client has the `client_id`.
    UnknownClient,
    /// The `redirect_uri` is missing or not registered for the client.
    InvalidRedirectUri,
    /// `client_id` or `redirect_uri` was sent twice.
    InvalidRequest,
    /// The request expired before it finished.
    RequestExpired,
    /// A logout request's `post_logout_redirect_uri` is not registered for
    /// its client, or it names no client.
    InvalidPostLogoutRedirectUri,
}

impl ErrorPage {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnknownClient => "unknown_client",
            Self::InvalidRedirectUri => "invalid_redirect_uri",
            Self::InvalidRequest => "invalid_request",
            Self::RequestExpired => "request_expired",
            Self::InvalidPostLogoutRedirectUri => "invalid_post_logout_redirect_uri",
        }
    }
}

/// An error sent back to the client's redirect URI (RFC 6749 §4.1.2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientError {
    pub error: &'static str,
    pub description: &'static str,
}

const fn client_error(error: &'static str, description: &'static str) -> ClientError {
    ClientError { error, description }
}

/// The application `client_id` names. `InvalidRequest` if `client_id` or
/// `redirect_uri` repeats; `UnknownClient` if it is missing or not a UUID.
pub fn client_id(params: &Params) -> Result<ApplicationId, ErrorPage> {
    if params.repeated("client_id") || params.repeated("redirect_uri") {
        return Err(ErrorPage::InvalidRequest);
    }
    params
        .single("client_id")
        .and_then(|id| Uuid::parse_str(id).ok())
        .map(ApplicationId)
        .ok_or(ErrorPage::UnknownClient)
}

/// The `redirect_uri`, when it is byte for byte one `client` registered.
pub fn registered_redirect_uri<'a>(
    params: &'a Params,
    client: &OidcClientEntity,
) -> Result<&'a str, ErrorPage> {
    params
        .single("redirect_uri")
        .filter(|uri| client.redirect_uris.iter().any(|known| known == uri))
        .ok_or(ErrorPage::InvalidRedirectUri)
}

/// The `state` to send back with an error: only when it was sent once.
pub fn echoed_state(params: &Params) -> Option<&str> {
    params.single("state")
}

/// A request that passed every rule, for a client whose redirect URI
/// matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidRequest {
    pub redirect_uri: String,
    /// Sorted and deduplicated.
    pub scopes: Vec<String>,
    pub state: Option<String>,
    pub nonce: Option<String>,
    pub code_challenge: String,
    pub prompt_none: bool,
    pub prompt_login: bool,
    pub prompt_consent: bool,
    pub max_age_secs: Option<u64>,
    pub login_hint: Option<String>,
}

impl ValidRequest {
    /// The request as it waits in Redis, accepted at `created_at_unix_ms`.
    pub fn into_state(self, application: ApplicationId, created_at_unix_ms: i64) -> RequestState {
        RequestState {
            application_id: application.0,
            redirect_uri: self.redirect_uri,
            scopes: self.scopes,
            state: self.state,
            nonce: self.nonce,
            code_challenge: self.code_challenge,
            prompt_none: self.prompt_none,
            prompt_login: self.prompt_login,
            prompt_consent: self.prompt_consent,
            max_age_secs: self.max_age_secs,
            login_hint: self.login_hint,
            created_at_unix_ms,
            consented_by: None,
        }
    }
}

/// Whether `challenge` is an S256 challenge: 43 base64url characters.
fn is_s256_challenge(challenge: &str) -> bool {
    challenge.len() == 43
        && challenge
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// Check a request whose client and redirect URI matched, in order:
///
/// 1. no parameter repeats;
/// 2. no `request` or `request_uri` (unsupported);
/// 3. `response_type` is `code`;
/// 4. `response_mode`, if any, is `query`;
/// 5. `scope` includes `openid`, and only scopes the client may request;
/// 6. PKCE with `S256` and a well-formed challenge;
/// 7. `prompt` holds known values, and `none` alone;
/// 8. `max_age` is a whole number of seconds;
/// 9. `state`, `nonce` and `login_hint` are not too long.
///
/// `id_token_hint`, `display`, `ui_locales`, `claims_locales`, `acr_values`
/// and `claims` are accepted and ignored.
pub fn validate(params: &Params, client: &OidcClientEntity) -> Result<ValidRequest, ClientError> {
    if params.has_repeats() {
        return Err(client_error(
            "invalid_request",
            "parameters must not repeat",
        ));
    }
    if params.present("request") {
        return Err(client_error(
            "request_not_supported",
            "request objects are not supported",
        ));
    }
    if params.present("request_uri") {
        return Err(client_error(
            "request_uri_not_supported",
            "request_uri is not supported",
        ));
    }
    match params.single("response_type") {
        None => {
            return Err(client_error("invalid_request", "response_type is required"));
        }
        Some("code") => {}
        Some(_) => {
            return Err(client_error(
                "unsupported_response_type",
                "only the code response type is supported",
            ));
        }
    }
    if params
        .single("response_mode")
        .is_some_and(|mode| mode != "query")
    {
        return Err(client_error(
            "invalid_request",
            "only the query response mode is supported",
        ));
    }
    let mut scopes: Vec<String> = params
        .single("scope")
        .unwrap_or_default()
        .split(' ')
        .filter(|scope| !scope.is_empty())
        .map(str::to_owned)
        .collect();
    scopes.sort_unstable();
    scopes.dedup();
    if !scopes.iter().any(|scope| scope == "openid") {
        return Err(client_error("invalid_scope", "openid is required"));
    }
    if !scopes
        .iter()
        .all(|scope| client.allowed_scopes.contains(scope))
    {
        return Err(client_error(
            "invalid_scope",
            "a scope is not allowed for this client",
        ));
    }
    if params.single("code_challenge_method") != Some("S256") {
        return Err(client_error(
            "invalid_request",
            "PKCE with S256 is required",
        ));
    }
    let code_challenge = params
        .single("code_challenge")
        .filter(|challenge| is_s256_challenge(challenge))
        .ok_or(client_error(
            "invalid_request",
            "code_challenge must be an S256 challenge",
        ))?;
    let (mut prompt_none, mut prompt_login, mut prompt_consent) = (false, false, false);
    let prompts: Vec<&str> = params
        .single("prompt")
        .unwrap_or_default()
        .split(' ')
        .filter(|prompt| !prompt.is_empty())
        .collect();
    for prompt in &prompts {
        match *prompt {
            "none" => prompt_none = true,
            "login" | "select_account" => prompt_login = true,
            "consent" => prompt_consent = true,
            _ => return Err(client_error("invalid_request", "unknown prompt value")),
        }
    }
    if prompt_none && prompts.len() > 1 {
        return Err(client_error(
            "invalid_request",
            "prompt=none must stand alone",
        ));
    }
    let max_age_secs = params
        .single("max_age")
        .map(str::parse::<u64>)
        .transpose()
        .map_err(|_| client_error("invalid_request", "max_age must be a number of seconds"))?;
    let state = params.single("state");
    let nonce = params.single("nonce");
    let login_hint = params.single("login_hint");
    if state.is_some_and(|state| state.len() > MAX_STATE_LEN)
        || nonce.is_some_and(|nonce| nonce.len() > MAX_NONCE_LEN)
        || login_hint.is_some_and(|hint| hint.len() > MAX_LOGIN_HINT_LEN)
    {
        return Err(client_error("invalid_request", "a parameter is too long"));
    }
    Ok(ValidRequest {
        redirect_uri: params.single("redirect_uri").unwrap_or_default().to_owned(),
        scopes,
        state: state.map(str::to_owned),
        nonce: nonce.map(str::to_owned),
        code_challenge: code_challenge.to_owned(),
        prompt_none,
        prompt_login,
        prompt_consent,
        max_age_secs,
        login_hint: login_hint.map(str::to_owned),
    })
}

/// The member's session, as an authorization request sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionFacts {
    pub member: Uuid,
    pub session: Uuid,
    /// When the member last authenticated, in Unix milliseconds.
    pub authenticated_at_ms: i64,
    pub methods: Vec<AuthMethod>,
}

/// Whether the member must sign in (again) before `request` goes on: there
/// is no session; or `prompt=login` and they last authenticated before the
/// request was made; or `max_age` has passed since they last authenticated.
pub fn needs_sign_in(session: Option<&SessionFacts>, request: &RequestState, now_ms: i64) -> bool {
    let Some(session) = session else {
        return true;
    };
    let stale_login =
        request.prompt_login && session.authenticated_at_ms < request.created_at_unix_ms;
    let too_old = request.max_age_secs.is_some_and(|max_age| {
        let max_age_ms = i64::try_from(max_age)
            .unwrap_or(i64::MAX)
            .saturating_mul(1000);
        now_ms.saturating_sub(session.authenticated_at_ms) > max_age_ms
    });
    stale_login || too_old
}

/// Whether `member` must consent before `request` goes on, given the scopes
/// they `recorded` consent to: not once they consented to this request; if
/// it asks with `prompt=consent`, always, even for a first-party client;
/// never for a first-party client otherwise; else unless `recorded` covers
/// every requested scope.
pub fn needs_consent(
    policy: ConsentPolicy,
    request: &RequestState,
    member: Uuid,
    recorded: Option<&[String]>,
) -> bool {
    if request.consented_by == Some(member) {
        return false;
    }
    if request.prompt_consent {
        return true;
    }
    match policy {
        ConsentPolicy::FirstParty => false,
        ConsentPolicy::Explicit => !recorded
            .is_some_and(|recorded| request.scopes.iter().all(|scope| recorded.contains(scope))),
    }
}

/// The sorted, deduplicated union of `recorded` and `requested`.
pub fn merge_scopes(recorded: &[String], requested: &[String]) -> Vec<String> {
    let mut scopes: Vec<String> = recorded.iter().chain(requested).cloned().collect();
    scopes.sort_unstable();
    scopes.dedup();
    scopes
}

/// `redirect_uri` with `pairs` added to its query; a query it has is kept.
pub fn client_redirect(redirect_uri: &str, pairs: &[(&str, &str)]) -> Result<String, Error> {
    let mut url = Url::parse(redirect_uri).map_err(|error| {
        Error::BusinessPanic(anyhow!("a registered redirect URI is invalid: {error}"))
    })?;
    url.query_pairs_mut().extend_pairs(pairs);
    Ok(url.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::db::oidc_client::ClientType;

    const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

    fn client() -> OidcClientEntity {
        OidcClientEntity {
            application_id: ApplicationId(Uuid::nil()),
            client_type: ClientType::Public,
            redirect_uris: vec!["https://rp.example/cb".to_owned()],
            post_logout_redirect_uris: Vec::new(),
            allowed_scopes: vec!["openid".to_owned(), "profile".to_owned()],
            access_token_lifetime_secs: 3600,
            id_token_lifetime_secs: 3600,
            refresh_token_lifetime_secs: 3600,
            consent_policy: ConsentPolicy::Explicit,
            groups_claim: "groups".to_owned(),
            roles_claim: "roles".to_owned(),
            group_filter: Vec::new(),
            profile_in_id_token: false,
            backchannel_logout_uri: None,
        }
    }

    fn base() -> Vec<(&'static str, &'static str)> {
        vec![
            ("client_id", "00000000-0000-0000-0000-000000000000"),
            ("redirect_uri", "https://rp.example/cb"),
            ("response_type", "code"),
            ("scope", "openid"),
            ("state", "xyz"),
            ("code_challenge", CHALLENGE),
            ("code_challenge_method", "S256"),
        ]
    }

    fn params(pairs: &[(&str, &str)]) -> Params {
        parse_params(
            pairs
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
        )
    }

    /// The base request with `name` set to `value` (removed if `None`).
    fn with(name: &str, value: Option<&str>) -> Params {
        let mut pairs: Vec<(&str, &str)> = base().into_iter().filter(|(n, _)| *n != name).collect();
        if let Some(value) = value {
            pairs.push((name, value));
        }
        params(&pairs)
    }

    fn error_of(params: &Params) -> &'static str {
        validate(params, &client()).unwrap_err().error
    }

    #[test]
    fn a_valid_request_passes() {
        let request = validate(&params(&base()), &client()).unwrap();
        assert_eq!(request.scopes, ["openid"]);
        assert_eq!(request.state.as_deref(), Some("xyz"));
        assert_eq!(request.redirect_uri, "https://rp.example/cb");
    }

    #[test]
    fn stage_one_errors_stay_on_the_error_page() {
        let mut twice = base();
        twice.push(("client_id", "00000000-0000-0000-0000-000000000000"));
        assert_eq!(client_id(&params(&twice)), Err(ErrorPage::InvalidRequest));
        assert_eq!(
            client_id(&with("client_id", Some("x"))),
            Err(ErrorPage::UnknownClient)
        );
        assert_eq!(
            client_id(&with("client_id", None)),
            Err(ErrorPage::UnknownClient)
        );
        let evil = with("redirect_uri", Some("https://evil.example/cb"));
        assert_eq!(
            registered_redirect_uri(&evil, &client()),
            Err(ErrorPage::InvalidRedirectUri)
        );
        // Byte for byte: a trailing slash is another URI.
        let slash = with("redirect_uri", Some("https://rp.example/cb/"));
        assert!(registered_redirect_uri(&slash, &client()).is_err());
    }

    #[test]
    fn repeated_parameters_are_refused_and_state_is_not_echoed() {
        let mut pairs = base();
        pairs.push(("state", "again"));
        let params = params(&pairs);
        assert_eq!(error_of(&params), "invalid_request");
        assert_eq!(echoed_state(&params), None);
    }

    #[test]
    fn empty_values_count_as_absent() {
        let mut pairs = base();
        pairs.push(("nonce", ""));
        let request = validate(&params(&pairs), &client()).unwrap();
        assert_eq!(request.nonce, None);
    }

    #[test]
    fn request_objects_are_unsupported() {
        assert_eq!(
            error_of(&with("request", Some("x"))),
            "request_not_supported"
        );
        assert_eq!(
            error_of(&with("request_uri", Some("x"))),
            "request_uri_not_supported"
        );
    }

    #[test]
    fn only_the_code_response_type_and_query_mode_work() {
        assert_eq!(error_of(&with("response_type", None)), "invalid_request");
        assert_eq!(
            error_of(&with("response_type", Some("token"))),
            "unsupported_response_type"
        );
        assert_eq!(
            error_of(&with("response_mode", Some("fragment"))),
            "invalid_request"
        );
        assert!(validate(&with("response_mode", Some("query")), &client()).is_ok());
    }

    #[test]
    fn scopes_need_openid_and_the_clients_permission() {
        assert_eq!(error_of(&with("scope", None)), "invalid_scope");
        assert_eq!(error_of(&with("scope", Some("profile"))), "invalid_scope");
        assert_eq!(
            error_of(&with("scope", Some("openid email"))),
            "invalid_scope"
        );
        let request = validate(&with("scope", Some("profile openid  profile")), &client()).unwrap();
        assert_eq!(request.scopes, ["openid", "profile"]);
    }

    #[test]
    fn pkce_with_s256_is_required() {
        assert_eq!(
            error_of(&with("code_challenge_method", None)),
            "invalid_request"
        );
        assert_eq!(
            error_of(&with("code_challenge_method", Some("plain"))),
            "invalid_request"
        );
        assert_eq!(error_of(&with("code_challenge", None)), "invalid_request");
        assert_eq!(
            error_of(&with("code_challenge", Some(&CHALLENGE[..42]))),
            "invalid_request"
        );
        let padded = format!("{}=", &CHALLENGE[..42]);
        assert_eq!(
            error_of(&with("code_challenge", Some(&padded))),
            "invalid_request"
        );
    }

    #[test]
    fn prompt_values_are_known_and_none_stands_alone() {
        assert_eq!(
            error_of(&with("prompt", Some("none login"))),
            "invalid_request"
        );
        assert_eq!(error_of(&with("prompt", Some("bogus"))), "invalid_request");
        let request = validate(&with("prompt", Some("select_account consent")), &client()).unwrap();
        assert!(request.prompt_login && request.prompt_consent && !request.prompt_none);
        assert!(
            validate(&with("prompt", Some("none")), &client())
                .unwrap()
                .prompt_none
        );
    }

    #[test]
    fn max_age_is_whole_seconds() {
        assert_eq!(error_of(&with("max_age", Some("-1"))), "invalid_request");
        assert_eq!(error_of(&with("max_age", Some("1.5"))), "invalid_request");
        let request = validate(&with("max_age", Some("300")), &client()).unwrap();
        assert_eq!(request.max_age_secs, Some(300));
    }

    #[test]
    fn long_values_are_refused() {
        let state = "s".repeat(2049);
        assert_eq!(error_of(&with("state", Some(&state))), "invalid_request");
        let nonce = "n".repeat(513);
        assert_eq!(error_of(&with("nonce", Some(&nonce))), "invalid_request");
        let hint = "h".repeat(257);
        assert_eq!(
            error_of(&with("login_hint", Some(&hint))),
            "invalid_request"
        );
        assert!(validate(&with("state", Some(&"s".repeat(2048))), &client()).is_ok());
    }

    fn request() -> RequestState {
        validate(&params(&base()), &client())
            .unwrap()
            .into_state(ApplicationId(Uuid::nil()), 1_000_000)
    }

    fn session(authenticated_at_ms: i64) -> SessionFacts {
        SessionFacts {
            member: Uuid::nil(),
            session: Uuid::nil(),
            authenticated_at_ms,
            methods: vec![AuthMethod::Passkey],
        }
    }

    #[test]
    fn sign_in_is_needed_without_a_session_and_for_prompt_login() {
        let mut request = request();
        assert!(needs_sign_in(None, &request, 1_000_000));
        assert!(!needs_sign_in(Some(&session(999_999)), &request, 1_000_000));
        request.prompt_login = true;
        assert!(needs_sign_in(Some(&session(999_999)), &request, 1_000_000));
        assert!(!needs_sign_in(
            Some(&session(1_000_000)),
            &request,
            1_000_001
        ));
    }

    #[test]
    fn sign_in_is_needed_once_max_age_passed() {
        let mut request = request();
        request.max_age_secs = Some(60);
        assert!(!needs_sign_in(Some(&session(0)), &request, 60_000));
        assert!(needs_sign_in(Some(&session(0)), &request, 60_001));
        request.max_age_secs = Some(u64::MAX);
        assert!(!needs_sign_in(Some(&session(i64::MIN)), &request, i64::MAX));
    }

    #[test]
    fn consent_follows_the_policy_and_the_record() {
        let member = Uuid::now_v7();
        let mut request = request();
        request.scopes = vec!["openid".to_owned(), "profile".to_owned()];
        assert!(!needs_consent(
            ConsentPolicy::FirstParty,
            &request,
            member,
            None
        ));
        assert!(needs_consent(
            ConsentPolicy::Explicit,
            &request,
            member,
            None
        ));
        let subset = ["openid".to_owned()];
        assert!(needs_consent(
            ConsentPolicy::Explicit,
            &request,
            member,
            Some(&subset)
        ));
        let superset = [
            "email".to_owned(),
            "openid".to_owned(),
            "profile".to_owned(),
        ];
        assert!(!needs_consent(
            ConsentPolicy::Explicit,
            &request,
            member,
            Some(&superset)
        ));

        request.prompt_consent = true;
        assert!(needs_consent(
            ConsentPolicy::FirstParty,
            &request,
            member,
            None
        ));
        assert!(needs_consent(
            ConsentPolicy::Explicit,
            &request,
            member,
            Some(&superset)
        ));

        request.consented_by = Some(member);
        assert!(!needs_consent(
            ConsentPolicy::Explicit,
            &request,
            member,
            None
        ));
        assert!(needs_consent(
            ConsentPolicy::Explicit,
            &request,
            Uuid::now_v7(),
            None
        ));
    }

    #[test]
    fn merged_scopes_are_a_sorted_union() {
        let recorded = ["openid".to_owned(), "profile".to_owned()];
        let requested = ["email".to_owned(), "openid".to_owned()];
        assert_eq!(
            merge_scopes(&recorded, &requested),
            ["email", "openid", "profile"]
        );
    }

    #[test]
    fn client_redirects_keep_the_query_and_encode_values() {
        let location = client_redirect(
            "https://rp.example/cb?tenant=a",
            &[("code", "azc_x"), ("iss", "http://localhost:8000")],
        )
        .unwrap();
        assert_eq!(
            location,
            "https://rp.example/cb?tenant=a&code=azc_x&iss=http%3A%2F%2Flocalhost%3A8000"
        );
    }
}
