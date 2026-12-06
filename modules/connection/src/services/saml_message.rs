//! SAML messages: reading an `AuthnRequest` or a `LogoutRequest` a service
//! provider sent through the browser, and writing the signed message that
//! answers it. Pure glue over saml-rs: no I/O, and every saml-rs call of
//! sign-on and single logout is here.
//!
//! A request is read with [`SignOn::open`] or [`Logout::open`] from the
//! bytes the browser sent ([`SamlInput`]); the answer is a [`SamlDelivery`]
//! for the browser to carry back.
//!
//! - A signed `AuthnRequest` is verified against the service provider's
//!   certificate, and refused when it has none; an unsigned one is
//!   accepted. A `LogoutRequest` must be signed.
//! - Replay and `IssueInstant` age are not checked: a sign-on request is
//!   read a second time once the member signed in, and a replayed one only
//!   yields a response at a registered assertion consumer service, for a
//!   member who is signed in.
//! - A sign-on response is an HTTP-POST form whose `Response` and
//!   `Assertion` are both signed (RSA-SHA256); the assertion lives
//!   [`ASSERTION_LIFETIME`]. `RelayState` is echoed unchanged.

use crate::config::Issuer;
use crate::entities::db::saml_attribute::{AttributeNameFormat, ClaimSource, SamlAttributeEntity};
use crate::entities::db::saml_service_provider::{
    NameIdFormat, SamlServiceProviderEntity, SloBinding,
};
use crate::entities::redis::saml::{SamlDelivery, SamlInput};
use crate::services::authorization::request::ErrorPage;
use crate::services::saml::{SAML_SLO_PATH, SAML_SSO_PATH, idp_entity_id, name_id_format_urn};
use crate::services::saml_certificate::SamlCredential;
use crate::utils::saml::{certificate_base64, certificate_pem, private_key_pem};
use anyhow::anyhow;
use base::Error;
use saml_rs::constants::{
    Binding, ParserType, authn_context_class_ref, name_id_format, status_code,
};
use saml_rs::metadata::{Endpoint, SpMetadataConfig, generate_sp_metadata};
use saml_rs::raw::{FlowOptions, HttpRequest, flow};
use saml_rs::{
    Attribute, AttributeValue, Attributes, AuthnContextComparison, AuthnContextReference,
    AuthnContextReferenceKind, AuthnRequest, BrowserInput, CertificatePem, Credentials,
    EndpointUrl, EntityId, ForceAuthn, FormField, Idp, IdpConfig, IdpValidationPolicy, IsPassive,
    LogoutRequest, MetadataTrustPolicy, NameId, NameIdPolicy, Outbound, PrivateKeyPem, Received,
    ReplayPolicy, RespondSlo, RespondSso, Saml, SamlError, SamlValidationContext, SloEndpoint,
    SpDescriptor, SsoEndpoint, SsoResponseBinding, Status, Subject, SubordinateStatusCode,
};
use serde_json::{Map, Value};
use std::time::{Duration, SystemTime};
use uuid::Uuid;

/// How long an assertion is valid.
pub const ASSERTION_LIFETIME: Duration = Duration::from_secs(300);
/// The largest request read, in bytes: of the raw query, or of the form
/// fields' names and values together.
pub const MAX_INPUT_BYTES: usize = 65_536;
/// Where the browser fetches a message that waited for the member
/// ([`SAML_DELIVERIES`](crate::entities::redis::saml::SAML_DELIVERIES)),
/// under the issuer.
pub const SAML_DELIVER_PATH: &str = "/saml/deliver";

/// Why a sign-on request is answered with an error response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// The request is passive, and the member must act.
    NoPassive,
    /// The member may not use the application, or gave up.
    RequestDenied,
    /// The request asks for another NameID format than the registered one,
    /// or the member has no value in it.
    InvalidNameIdPolicy,
    /// None of the exactly requested authentication contexts is met.
    NoAuthnContext,
    /// The request names its subject.
    RequestUnsupported,
}

impl Failure {
    /// The second-level status code.
    const fn status_code(self) -> &'static str {
        match self {
            Self::NoPassive => status_code::NO_PASSIVE,
            Self::RequestDenied => status_code::REQUEST_DENIED,
            Self::InvalidNameIdPolicy => status_code::INVALID_NAME_ID_POLICY,
            Self::NoAuthnContext => status_code::NO_AUTHN_CONTEXT,
            Self::RequestUnsupported => status_code::REQUEST_UNSUPPORTED,
        }
    }
}

/// The size [`MAX_INPUT_BYTES`] bounds.
pub fn input_len(input: &SamlInput) -> usize {
    match input {
        SamlInput::Redirect { query } => query.len(),
        SamlInput::Post { fields } => fields.iter().fold(0_usize, |total, (name, value)| {
            total.saturating_add(name.len()).saturating_add(value.len())
        }),
    }
}

/// The `Issuer` of the `message` in `input`, unverified: only to find the
/// service provider whose settings the message is then read with.
pub fn peek_issuer(input: &SamlInput, message: ParserType) -> Option<String> {
    let (binding, request) = match input {
        SamlInput::Redirect { query } => (
            Binding::Redirect,
            HttpRequest::redirect(
                url::form_urlencoded::parse(query.as_bytes())
                    .into_owned()
                    .collect(),
            ),
        ),
        SamlInput::Post { fields } => (Binding::Post, HttpRequest::post(fields.clone())),
    };
    let mut options = FlowOptions::default();
    options.binding = Some(binding);
    options.parser_type = Some(message);
    flow(&options, &request)
        .ok()?
        .extract
        .get_str("issuer")
        .map(str::to_owned)
}

/// Whether a request may be answered at the assertion consumer service it
/// names, given the `registered` ones. `InvalidRequest` when it names both
/// a URL and an index, or a response binding other than HTTP-POST;
/// `InvalidRedirectUri` when the URL is not byte for byte a registered one,
/// or the index is not one's position.
pub fn check_acs(
    acs_url: Option<&str>,
    acs_index: Option<u16>,
    binding_is_post: bool,
    registered: &[String],
) -> Result<(), ErrorPage> {
    if !binding_is_post || (acs_url.is_some() && acs_index.is_some()) {
        return Err(ErrorPage::InvalidRequest);
    }
    let known_url = acs_url.is_none_or(|url| registered.iter().any(|known| known == url));
    let known_index = acs_index.is_none_or(|index| usize::from(index) < registered.len());
    if known_url && known_index {
        Ok(())
    } else {
        Err(ErrorPage::InvalidRedirectUri)
    }
}

/// The authentication context class to answer a request for
/// `requested_classes` with: the first of `PasswordProtectedTransport`,
/// `Password` and `unspecified` it lists; if none, `NoAuthnContext` when
/// the comparison is `exact`, else `unspecified`.
pub fn authn_context(exact: bool, requested_classes: &[&str]) -> Result<&'static str, Failure> {
    let offered = [
        authn_context_class_ref::PASSWORD_PROTECTED_TRANSPORT,
        authn_context_class_ref::PASSWORD,
        authn_context_class_ref::UNSPECIFIED,
    ];
    match offered
        .into_iter()
        .find(|class| requested_classes.contains(class))
    {
        Some(class) => Ok(class),
        None if exact => Err(Failure::NoAuthnContext),
        None => Ok(authn_context_class_ref::UNSPECIFIED),
    }
}

/// The NameID of `member` in `format`: persistent is the member's ID (the
/// OIDC `sub`); an email address is the `email` claim, and
/// `InvalidNameIdPolicy` without one; transient is a fresh random ID.
pub fn name_id_value(
    format: NameIdFormat,
    member: Uuid,
    claims: &Map<String, Value>,
) -> Result<String, Failure> {
    match format {
        NameIdFormat::Persistent => Ok(member.hyphenated().to_string()),
        NameIdFormat::EmailAddress => claims
            .get("email")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or(Failure::InvalidNameIdPolicy),
        NameIdFormat::Transient => Ok(format!("_{}", Uuid::new_v4().simple())),
    }
}

/// The attributes `rows` release about `member`, each with its values:
/// `sub` is the member's ID; any other source is the claim of that name, a
/// string as one value, a boolean as `true` or `false`, an array as its
/// strings. An attribute whose claim is missing or empty is left out.
pub fn attributes_of(
    rows: &[SamlAttributeEntity],
    member: Uuid,
    claims: &Map<String, Value>,
) -> Vec<(String, AttributeNameFormat, Vec<String>)> {
    rows.iter()
        .filter_map(|row| {
            let values = match row.source {
                ClaimSource::Sub => vec![member.hyphenated().to_string()],
                source => match claims.get(source.as_str())? {
                    Value::String(text) => vec![text.clone()],
                    Value::Bool(flag) => vec![flag.to_string()],
                    Value::Array(items) => items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_owned))
                        .collect(),
                    _ => Vec::new(),
                },
            };
            (!values.is_empty()).then(|| (row.name.clone(), row.name_format, values))
        })
        .collect()
}

/// Whether `name_id`, in `format`, names `member`, whose primary email
/// address is `email`. A transient NameID names nobody.
pub fn names_member(
    format: NameIdFormat,
    name_id: Option<&str>,
    member: Uuid,
    email: Option<&str>,
) -> bool {
    let Some(name_id) = name_id else {
        return false;
    };
    match format {
        NameIdFormat::Persistent => name_id == member.hyphenated().to_string(),
        NameIdFormat::EmailAddress => email == Some(name_id),
        NameIdFormat::Transient => false,
    }
}

const fn name_id_format_of(format: NameIdFormat) -> saml_rs::NameIdFormat {
    match format {
        NameIdFormat::Persistent => saml_rs::NameIdFormat::Persistent,
        NameIdFormat::EmailAddress => saml_rs::NameIdFormat::EmailAddress,
        NameIdFormat::Transient => saml_rs::NameIdFormat::Transient,
    }
}

const fn attribute_name_format_of(format: AttributeNameFormat) -> saml_rs::AttributeNameFormat {
    match format {
        AttributeNameFormat::Unspecified => saml_rs::AttributeNameFormat::Unspecified,
        AttributeNameFormat::Uri => saml_rs::AttributeNameFormat::Uri,
        AttributeNameFormat::Basic => saml_rs::AttributeNameFormat::Basic,
    }
}

/// This identity provider, signing with `credential`. Publishing the
/// single logout endpoints also makes an assertion carry a `SessionIndex`.
fn identity_provider(issuer: &Issuer, credential: &SamlCredential) -> Result<Saml<Idp>, SamlError> {
    let sso = issuer.endpoint(SAML_SSO_PATH);
    let slo = issuer.endpoint(SAML_SLO_PATH);
    let credentials = Credentials {
        signing_key: Some(PrivateKeyPem::new(private_key_pem(&credential.private_key))),
        signing_certificate: Some(CertificatePem::new(certificate_pem(
            &credential.certificate,
        ))),
        ..Credentials::default()
    };
    Saml::idp(
        IdpConfig::builder(EntityId::try_new(idp_entity_id(issuer))?)
            .sso_endpoint(SsoEndpoint::redirect(sso.clone())?)
            .sso_endpoint(SsoEndpoint::post(sso)?)
            .slo_endpoint(SloEndpoint::redirect(slo.clone())?)
            .slo_endpoint(SloEndpoint::post(slo)?)
            .credentials(credentials)
            .issuance_lifetime(ASSERTION_LIFETIME)
            .validation(IdpValidationPolicy::recommended())
            .build()?,
    )
}

/// The registered service provider `provider`, as saml-rs reads a peer.
fn service_provider(provider: &SamlServiceProviderEntity) -> Result<SpDescriptor, SamlError> {
    let assertion_consumer_service = provider
        .acs_urls
        .iter()
        .enumerate()
        .map(|(position, url)| Endpoint {
            binding: Binding::Post,
            location: url.clone(),
            index: u16::try_from(position).ok(),
            is_default: position == 0,
        })
        .collect();
    let slo_binding = match provider.slo_binding {
        SloBinding::Redirect => Binding::Redirect,
        SloBinding::Post => Binding::Post,
    };
    let xml = generate_sp_metadata(&SpMetadataConfig {
        entity_id: provider.entity_id.clone(),
        signing_certs: provider
            .sp_certificate
            .iter()
            .map(|der| certificate_base64(der))
            .collect(),
        want_assertions_signed: true,
        authn_requests_signed: false,
        name_id_format: vec![name_id_format_urn(provider.name_id_format).to_owned()],
        assertion_consumer_service,
        single_logout_service: provider
            .slo_url
            .iter()
            .map(|url| Endpoint::new(slo_binding, url.clone()))
            .collect(),
        ..SpMetadataConfig::default()
    })?;
    SpDescriptor::from_metadata_xml_for(
        EntityId::try_new(provider.entity_id.clone())?,
        &xml,
        MetadataTrustPolicy::UnsignedForCompatibility,
    )
}

fn form_fields(fields: &[(String, String)]) -> Vec<FormField> {
    fields
        .iter()
        .map(|(name, value)| FormField::new(name.clone(), value.clone()))
        .collect()
}

/// Replay and age checks stay off (see the module documentation).
fn validation(now: SystemTime) -> SamlValidationContext<'static> {
    SamlValidationContext::new(now, ReplayPolicy::DisabledForCompatibility)
}

/// A message this provider could not write: its own settings or saml-rs
/// refused it, not the service provider's request.
fn unwritable(error: SamlError) -> Error {
    Error::BusinessPanic(anyhow!("could not write a SAML message: {error}"))
}

/// How the browser carries `outbound` to the service provider.
fn delivery<Message>(outbound: &Outbound<Message>) -> Result<SamlDelivery, Error> {
    if let Ok(form) = outbound.post_form() {
        return Ok(SamlDelivery::Post {
            action: form.action().as_str().to_owned(),
            fields: form
                .fields()
                .iter()
                .map(|field| (field.name().to_owned(), field.value().to_owned()))
                .collect(),
        });
    }
    let location = outbound.redirect_url().map_err(unwritable)?;
    Ok(SamlDelivery::Redirect {
        location: location.to_owned(),
    })
}

/// A verified sign-on request of one service provider.
pub struct SignOn {
    idp: Saml<Idp>,
    sp: SpDescriptor,
    request: Received<AuthnRequest>,
}

impl SignOn {
    /// Read the `AuthnRequest` in `input`, sent by `provider` at `now` to
    /// the identity provider of `issuer`, which signs with `credential`.
    pub fn open(
        issuer: &Issuer,
        credential: &SamlCredential,
        provider: &SamlServiceProviderEntity,
        input: &SamlInput,
        now: SystemTime,
    ) -> Result<Self, SamlError> {
        let idp = identity_provider(issuer, credential)?;
        let sp = service_provider(provider)?;
        let input = match input {
            SamlInput::Redirect { query } => BrowserInput::<AuthnRequest>::redirect(query.clone()),
            SamlInput::Post { fields } => BrowserInput::<AuthnRequest>::post(form_fields(fields)),
        };
        let request = idp.receive_sso(&sp, input, validation(now))?;
        Ok(Self { idp, sp, request })
    }

    /// [`check_acs`] for this request and the assertion consumer services
    /// of `provider`.
    pub fn check_acs(&self, provider: &SamlServiceProviderEntity) -> Result<(), ErrorPage> {
        let message = self.request.message();
        check_acs(
            message.acs_url().map(EndpointUrl::as_str),
            message.acs_index(),
            matches!(
                message.protocol_binding(),
                None | Some(SsoResponseBinding::Post)
            ),
            &provider.acs_urls,
        )
    }

    /// Whether the member must authenticate again (`ForceAuthn`).
    pub fn force_authn(&self) -> bool {
        self.request.message().force_authn() == Some(ForceAuthn::Required)
    }

    /// Whether no page may be shown (`IsPassive`).
    pub fn is_passive(&self) -> bool {
        self.request.message().is_passive() == Some(IsPassive::Required)
    }

    /// The subject and the authentication context class a successful
    /// response names, or why there is none:
    ///
    /// 1. a request that names its subject is `RequestUnsupported`;
    /// 2. a `NameIDPolicy` whose `Format` is neither `unspecified` nor the
    ///    registered format is `InvalidNameIdPolicy`;
    /// 3. the requested authentication context must be met
    ///    ([`authn_context`]);
    /// 4. the member must have a NameID in the registered format
    ///    ([`name_id_value`]).
    fn subject(
        &self,
        provider: &SamlServiceProviderEntity,
        member: Uuid,
        claims: &Map<String, Value>,
    ) -> Result<(Subject, &'static str), Failure> {
        let message = self.request.message();
        if message.requested_subject().is_some() {
            return Err(Failure::RequestUnsupported);
        }
        let policy = message.name_id_policy();
        let requested_format = policy
            .and_then(NameIdPolicy::format)
            .map(saml_rs::NameIdFormat::as_uri);
        if requested_format.is_some_and(|format| {
            format != name_id_format::UNSPECIFIED
                && format != name_id_format_urn(provider.name_id_format)
        }) {
            return Err(Failure::InvalidNameIdPolicy);
        }
        let class = match message.requested_authn_context() {
            None => authn_context_class_ref::UNSPECIFIED,
            Some(requested) => {
                let classes: Vec<&str> = requested
                    .references()
                    .iter()
                    .filter(|reference| reference.kind() == AuthnContextReferenceKind::Class)
                    .map(AuthnContextReference::uri)
                    .collect();
                authn_context(
                    requested.comparison() == AuthnContextComparison::Exact,
                    &classes,
                )?
            }
        };
        let name_id = NameId::with_qualifiers(
            name_id_value(provider.name_id_format, member, claims)?,
            Some(name_id_format_of(provider.name_id_format)),
            None,
            policy
                .and_then(NameIdPolicy::sp_name_qualifier)
                .map(str::to_owned),
            None,
        );
        Ok((Subject::new(name_id, Vec::new()), class))
    }

    /// The signed response that tells `provider` that `member`, who
    /// authenticated at `authenticated_at` and has `claims`, signed on,
    /// with the attributes `rows` release; or the error response the
    /// request's demands lead to.
    pub fn answer(
        &self,
        provider: &SamlServiceProviderEntity,
        rows: &[SamlAttributeEntity],
        member: Uuid,
        authenticated_at: SystemTime,
        claims: &Map<String, Value>,
    ) -> Result<SamlDelivery, Error> {
        let (subject, class) = match self.subject(provider, member, claims) {
            Ok(found) => found,
            Err(failure) => return self.fail(failure),
        };
        let attributes = attributes_of(rows, member, claims)
            .into_iter()
            .map(|(name, format, values)| {
                Attribute::with_name_format(
                    name,
                    attribute_name_format_of(format),
                    values.into_iter().map(AttributeValue::new).collect(),
                )
            })
            .collect();
        let options = RespondSso::post()
            .apply_web_browser_sso_generation_rules()
            .sign_response()
            .attributes(Attributes::new(attributes))
            // Never later than the response itself, which saml-rs refuses.
            .authn_instant(authenticated_at.min(SystemTime::now()))
            .authn_context(AuthnContextReference::class(class).map_err(unwritable)?);
        let response = self
            .idp
            .respond_sso(&self.sp, &self.request, subject, options)
            .map_err(unwritable)?;
        delivery(&response)
    }

    /// The signed error response for `failure`: no assertion, and the
    /// status `Responder` with the failure's second-level code.
    pub fn fail(&self, failure: Failure) -> Result<SamlDelivery, Error> {
        let status = Status::responder().with_subordinate(
            SubordinateStatusCode::try_new(failure.status_code()).map_err(unwritable)?,
        );
        // An error response carries no subject; saml-rs still takes one.
        let subject = Subject::new(NameId::generate_transient(), Vec::new());
        let response = self
            .idp
            .respond_sso(
                &self.sp,
                &self.request,
                subject,
                RespondSso::post().sign_response().status(status),
            )
            .map_err(unwritable)?;
        delivery(&response)
    }
}

/// A verified logout request of one service provider.
pub struct Logout {
    idp: Saml<Idp>,
    sp: SpDescriptor,
    request: Received<LogoutRequest>,
}

impl Logout {
    /// Read the `LogoutRequest` in `input`; the parameters are those of
    /// [`SignOn::open`]. An unsigned request, and one past its
    /// `NotOnOrAfter`, is refused.
    pub fn open(
        issuer: &Issuer,
        credential: &SamlCredential,
        provider: &SamlServiceProviderEntity,
        input: &SamlInput,
        now: SystemTime,
    ) -> Result<Self, SamlError> {
        let idp = identity_provider(issuer, credential)?;
        let sp = service_provider(provider)?;
        let input = match input {
            SamlInput::Redirect { query } => BrowserInput::<LogoutRequest>::redirect(query.clone()),
            SamlInput::Post { fields } => BrowserInput::<LogoutRequest>::post(form_fields(fields)),
        };
        let request = idp.receive_slo(&sp, input, validation(now))?;
        Ok(Self { idp, sp, request })
    }

    /// The NameID the request is about. Its `SessionIndex` is not read:
    /// the session that ends is the browser's.
    pub fn name_id(&self) -> Option<&str> {
        self.request.message().name_id().map(NameId::value)
    }

    /// The signed `LogoutResponse` (`Success`), for the service provider's
    /// single logout URL over `binding`.
    pub fn respond(&self, binding: SloBinding) -> Result<SamlDelivery, Error> {
        let options = match binding {
            SloBinding::Redirect => RespondSlo::redirect(),
            SloBinding::Post => RespondSlo::post(),
        };
        let response = self
            .idp
            .respond_slo(&self.sp, &self.request, options)
            .map_err(unwritable)?;
        delivery(&response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::db::application::ApplicationId;
    use crate::services::saml::idp_metadata;
    use crate::utils::saml::self_signed_certificate;
    use crate::utils::signing_key::generate_rsa_key;
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use saml_rs::{
        AcsEndpoint, AssertionSignaturePolicy, AuthnRequestSigningPolicy, IdpDescriptor,
        PendingAuthnRequest, RelayStateParam, RequestedAuthnContext, SamlInstant, Sp, SpConfig,
        SpValidationPolicy, SsoResponse, SsoSession, StartSso,
    };
    use serde_json::json;
    use std::sync::LazyLock;
    use time::macros::datetime;
    use time::{Date, Month, PrimitiveDateTime, Time};

    const SP_ENTITY_ID: &str = "https://sp.example.com/metadata";
    const ACS: &str = "https://sp.example.com/acs";
    const KERBEROS: &str = "urn:oasis:names:tc:SAML:2.0:ac:classes:Kerberos";

    fn credential() -> SamlCredential {
        let private_key = generate_rsa_key().unwrap();
        let certificate = self_signed_certificate(&private_key, datetime!(2026-12-01 00:00))
            .unwrap()
            .0;
        SamlCredential {
            private_key,
            certificate,
        }
    }

    /// The identity provider's and the service provider's keys: RSA keys
    /// are slow to make, and no test changes them.
    static IDP: LazyLock<SamlCredential> = LazyLock::new(credential);
    static SP: LazyLock<SamlCredential> = LazyLock::new(credential);

    fn issuer() -> Issuer {
        Issuer::try_from("https://id.example.com".to_owned()).unwrap()
    }

    /// A saml-rs service provider and its row in the registry.
    struct Peer {
        sp: Saml<Sp>,
        idp: IdpDescriptor,
        provider: SamlServiceProviderEntity,
    }

    /// A service provider that asks for NameIDs in `format`, signs its
    /// requests if `signs`, and whose certificate is registered if
    /// `registered`.
    fn peer(format: NameIdFormat, signs: bool, registered: bool) -> Peer {
        let sp = Saml::sp(
            SpConfig::builder(EntityId::try_new(SP_ENTITY_ID).unwrap())
                .acs_endpoint(AcsEndpoint::post(ACS).unwrap())
                .name_id_format(name_id_format_of(format))
                .credentials(Credentials {
                    signing_key: Some(PrivateKeyPem::new(private_key_pem(&SP.private_key))),
                    signing_certificate: Some(CertificatePem::new(certificate_pem(
                        &SP.certificate,
                    ))),
                    ..Credentials::default()
                })
                .validation(SpValidationPolicy {
                    assertions: AssertionSignaturePolicy::RequireSigned,
                    authn_requests: if signs {
                        AuthnRequestSigningPolicy::Sign
                    } else {
                        AuthnRequestSigningPolicy::DoNotSignForCompatibility
                    },
                    ..SpValidationPolicy::recommended()
                })
                .build()
                .unwrap(),
        )
        .unwrap();
        let issuer = issuer();
        let idp = IdpDescriptor::from_metadata_xml_for(
            EntityId::try_new(idp_entity_id(&issuer)).unwrap(),
            &idp_metadata(&issuer, std::slice::from_ref(&IDP.certificate)).unwrap(),
            MetadataTrustPolicy::UnsignedForCompatibility,
        )
        .unwrap();
        Peer {
            sp,
            idp,
            provider: SamlServiceProviderEntity {
                application_id: ApplicationId(Uuid::now_v7()),
                entity_id: SP_ENTITY_ID.to_owned(),
                acs_urls: vec![ACS.to_owned()],
                name_id_format: format,
                sp_certificate: registered.then(|| SP.certificate.clone()),
                slo_url: None,
                slo_binding: SloBinding::Redirect,
            },
        }
    }

    /// What the browser carries to `/saml/sso` for `outbound`.
    fn input_of(outbound: &Outbound<AuthnRequest>) -> SamlInput {
        match outbound.post_form() {
            Ok(form) => SamlInput::Post {
                fields: form
                    .fields()
                    .iter()
                    .map(|field| (field.name().to_owned(), field.value().to_owned()))
                    .collect(),
            },
            Err(_) => SamlInput::Redirect {
                query: outbound
                    .redirect_url()
                    .unwrap()
                    .split_once('?')
                    .unwrap()
                    .1
                    .to_owned(),
            },
        }
    }

    impl Peer {
        /// Start a sign-on and read its request as the identity provider.
        fn begin(&self, start: StartSso) -> (PendingAuthnRequest, SignOn) {
            let started = self.sp.start_sso(&self.idp, start).unwrap();
            let sign_on = self.open(&started.outbound).unwrap();
            (started.pending, sign_on)
        }

        fn open(&self, outbound: &Outbound<AuthnRequest>) -> Result<SignOn, SamlError> {
            SignOn::open(
                &issuer(),
                &IDP,
                &self.provider,
                &input_of(outbound),
                SystemTime::now(),
            )
        }

        /// The answer for a member with `claims`, who just authenticated.
        fn answer(
            &self,
            sign_on: &SignOn,
            member: Uuid,
            claims: &Map<String, Value>,
        ) -> SamlDelivery {
            sign_on
                .answer(&self.provider, &[], member, SystemTime::now(), claims)
                .unwrap()
        }

        /// Finish the sign-on `pending` with `delivery`, as the service
        /// provider.
        fn finish(
            &self,
            pending: &PendingAuthnRequest,
            delivery: &SamlDelivery,
        ) -> Result<SsoSession, SamlError> {
            let SamlDelivery::Post { action, fields } = delivery else {
                panic!("a sign-on response is posted");
            };
            assert_eq!(action, ACS);
            self.sp.finish_sso(
                &self.idp,
                pending,
                BrowserInput::<SsoResponse>::post(form_fields(fields)),
                validation(SystemTime::now()),
            )
        }
    }

    /// The field `name` of a posted `delivery`.
    fn field<'a>(delivery: &'a SamlDelivery, name: &str) -> Option<&'a str> {
        let SamlDelivery::Post { fields, .. } = delivery else {
            panic!("a sign-on response is posted");
        };
        fields
            .iter()
            .find(|(field, _)| field == name)
            .map(|(_, value)| value.as_str())
    }

    /// The `Response` XML of `delivery`.
    fn response_xml(delivery: &SamlDelivery) -> String {
        let encoded = field(delivery, "SAMLResponse").unwrap();
        String::from_utf8(STANDARD.decode(encoded).unwrap()).unwrap()
    }

    /// `instant` (`YYYY-MM-DDThh:mm:ss…Z`), to the second.
    fn seconds(instant: &SamlInstant) -> PrimitiveDateTime {
        let text = instant.as_str();
        let number = |range: std::ops::Range<usize>| text[range].parse::<u8>().unwrap();
        PrimitiveDateTime::new(
            Date::from_calendar_date(
                text[0..4].parse().unwrap(),
                Month::try_from(number(5..7)).unwrap(),
                number(8..10),
            )
            .unwrap(),
            Time::from_hms(number(11..13), number(14..16), number(17..19)).unwrap(),
        )
    }

    fn claims() -> Map<String, Value> {
        let Value::Object(claims) = json!({
            "name": "Alice",
            "email": "alice@example.com",
            "email_verified": true,
            "groups": ["staff", "wiki-editors"],
            "roles": [],
        }) else {
            unreachable!()
        };
        claims
    }

    fn row(name: &str, source: ClaimSource) -> SamlAttributeEntity {
        SamlAttributeEntity {
            application_id: ApplicationId(Uuid::nil()),
            name: name.to_owned(),
            name_format: AttributeNameFormat::Basic,
            source,
        }
    }

    #[test]
    fn redirect_and_post_requests_get_a_response_the_service_provider_accepts() {
        let peer = peer(NameIdFormat::Persistent, false, false);
        let member = Uuid::now_v7();
        for start in [StartSso::redirect(), StartSso::post()] {
            let relay_state = RelayStateParam::try_from_option(Some("state-1")).unwrap();
            let (pending, sign_on) = peer.begin(start.relay_state(relay_state));
            assert_eq!(sign_on.check_acs(&peer.provider), Ok(()));
            assert!(!sign_on.force_authn());
            assert!(!sign_on.is_passive());
            let delivery = sign_on
                .answer(
                    &peer.provider,
                    &[row("mail", ClaimSource::Email)],
                    member,
                    SystemTime::now(),
                    &claims(),
                )
                .unwrap();
            assert_eq!(field(&delivery, "RelayState"), Some("state-1"));
            let xml = response_xml(&delivery);
            assert_eq!(xml.matches("<ds:SignatureValue").count(), 2, "{xml}");

            let session = peer.finish(&pending, &delivery).unwrap();
            assert_eq!(session.name_id().value(), member.to_string());
            assert_eq!(session.in_response_to(), Some(pending.request_id()));
            let audience: Vec<&str> = session.audience().iter().map(EntityId::as_str).collect();
            assert_eq!(audience, [SP_ENTITY_ID]);
            let lifetime = seconds(session.not_on_or_after().unwrap())
                - seconds(session.assertion_issue_instant());
            assert_eq!(lifetime, time::Duration::seconds(300));
            let mail = session.attributes().get("mail").unwrap();
            assert_eq!(mail.values()[0].as_str(), "alice@example.com");
            assert_eq!(
                session
                    .authn_session()
                    .authn_context()
                    .unwrap()
                    .class_reference(),
                Some(&AuthnContextReference::unspecified_class())
            );
        }
    }

    #[test]
    fn a_name_id_follows_the_registered_format() {
        let member = Uuid::now_v7();
        let claims = claims();
        assert_eq!(
            name_id_value(NameIdFormat::Persistent, member, &claims),
            Ok(member.to_string())
        );
        assert_eq!(
            name_id_value(NameIdFormat::EmailAddress, member, &claims).as_deref(),
            Ok("alice@example.com")
        );
        let transient = name_id_value(NameIdFormat::Transient, member, &claims).unwrap();
        assert!(
            transient.starts_with('_') && transient.len() == 33,
            "{transient}"
        );
        assert_ne!(
            name_id_value(NameIdFormat::Transient, member, &claims).unwrap(),
            transient
        );
    }

    #[test]
    fn a_member_without_an_email_address_fails_an_email_name_id() {
        let peer = peer(NameIdFormat::EmailAddress, false, false);
        let (pending, sign_on) = peer.begin(StartSso::post());
        let delivery = peer.answer(&sign_on, Uuid::now_v7(), &Map::new());
        let xml = response_xml(&delivery);
        assert!(xml.contains(status_code::RESPONDER), "{xml}");
        assert!(xml.contains(status_code::INVALID_NAME_ID_POLICY), "{xml}");
        assert!(!xml.contains("Assertion"), "{xml}");
        assert!(peer.finish(&pending, &delivery).is_err());

        let with_email = peer.answer(&sign_on, Uuid::now_v7(), &claims());
        let session = peer.finish(&pending, &with_email).unwrap();
        assert_eq!(session.name_id().value(), "alice@example.com");
    }

    #[test]
    fn a_request_for_another_name_id_format_is_refused() {
        let mut peer = peer(NameIdFormat::Transient, false, false);
        let (_, sign_on) = peer.begin(StartSso::post());
        peer.provider.name_id_format = NameIdFormat::Persistent;
        let delivery = peer.answer(&sign_on, Uuid::now_v7(), &claims());
        assert!(response_xml(&delivery).contains(status_code::INVALID_NAME_ID_POLICY));
    }

    #[test]
    fn the_authentication_context_is_one_of_the_three_offered() {
        use authn_context_class_ref::{PASSWORD, PASSWORD_PROTECTED_TRANSPORT, UNSPECIFIED};
        assert_eq!(authn_context(false, &[]), Ok(UNSPECIFIED));
        assert_eq!(
            authn_context(true, &[KERBEROS, PASSWORD_PROTECTED_TRANSPORT]),
            Ok(PASSWORD_PROTECTED_TRANSPORT)
        );
        assert_eq!(authn_context(true, &[PASSWORD]), Ok(PASSWORD));
        assert_eq!(
            authn_context(true, &[KERBEROS]),
            Err(Failure::NoAuthnContext)
        );
        assert_eq!(authn_context(false, &[KERBEROS]), Ok(UNSPECIFIED));
    }

    #[test]
    fn an_exactly_requested_context_is_answered_or_fails() {
        let peer = peer(NameIdFormat::Persistent, false, false);
        let answer = |class: &str| {
            let requested = RequestedAuthnContext::new(
                AuthnContextComparison::Exact,
                vec![AuthnContextReference::class(class).unwrap()],
            )
            .unwrap();
            let (pending, sign_on) =
                peer.begin(StartSso::post().requested_authn_context(requested));
            (pending, peer.answer(&sign_on, Uuid::now_v7(), &claims()))
        };
        let (pending, delivery) = answer(authn_context_class_ref::PASSWORD_PROTECTED_TRANSPORT);
        let session = peer.finish(&pending, &delivery).unwrap();
        assert_eq!(
            session
                .authn_session()
                .authn_context()
                .unwrap()
                .class_reference()
                .map(AuthnContextReference::uri),
            Some(authn_context_class_ref::PASSWORD_PROTECTED_TRANSPORT)
        );
        let (_, delivery) = answer(KERBEROS);
        assert!(response_xml(&delivery).contains(status_code::NO_AUTHN_CONTEXT));
    }

    #[test]
    fn a_response_goes_to_a_registered_assertion_consumer_service_only() {
        let registered = [ACS.to_owned(), "https://sp.example.com/acs2".to_owned()];
        assert_eq!(check_acs(None, None, true, &registered), Ok(()));
        assert_eq!(check_acs(Some(ACS), None, true, &registered), Ok(()));
        assert_eq!(check_acs(None, Some(1), true, &registered), Ok(()));
        assert_eq!(
            check_acs(Some("https://evil.example/acs"), None, true, &registered),
            Err(ErrorPage::InvalidRedirectUri)
        );
        assert_eq!(
            check_acs(None, Some(2), true, &registered),
            Err(ErrorPage::InvalidRedirectUri)
        );
        assert_eq!(
            check_acs(Some(ACS), Some(0), true, &registered),
            Err(ErrorPage::InvalidRequest)
        );
        assert_eq!(
            check_acs(Some(ACS), None, false, &registered),
            Err(ErrorPage::InvalidRequest)
        );
    }

    #[test]
    fn attributes_carry_the_claims_that_have_a_value() {
        let member = Uuid::now_v7();
        let rows = [
            row("uid", ClaimSource::Sub),
            row("groups", ClaimSource::Groups),
            row("verified", ClaimSource::EmailVerified),
            row("locale", ClaimSource::Locale),
            row("roles", ClaimSource::Roles),
        ];
        let attributes = attributes_of(&rows, member, &claims());
        let basic = AttributeNameFormat::Basic;
        assert_eq!(
            attributes,
            [
                ("uid".to_owned(), basic, vec![member.to_string()]),
                (
                    "groups".to_owned(),
                    basic,
                    vec!["staff".to_owned(), "wiki-editors".to_owned()]
                ),
                ("verified".to_owned(), basic, vec!["true".to_owned()]),
            ]
        );
    }

    #[test]
    fn a_signed_request_needs_the_service_provider_certificate() {
        let unregistered = peer(NameIdFormat::Persistent, true, false);
        let started = unregistered
            .sp
            .start_sso(&unregistered.idp, StartSso::redirect())
            .unwrap();
        assert!(unregistered.open(&started.outbound).is_err());

        let registered = peer(NameIdFormat::Persistent, true, true);
        assert!(registered.open(&started.outbound).is_ok());
    }

    #[test]
    fn only_a_stable_name_id_names_a_member() {
        let member = Uuid::now_v7();
        let id = member.to_string();
        let email = Some("alice@example.com");
        assert!(names_member(
            NameIdFormat::Persistent,
            Some(&id),
            member,
            None
        ));
        assert!(!names_member(
            NameIdFormat::Persistent,
            Some(&Uuid::now_v7().to_string()),
            member,
            None
        ));
        assert!(names_member(
            NameIdFormat::EmailAddress,
            Some("alice@example.com"),
            member,
            email
        ));
        assert!(!names_member(
            NameIdFormat::EmailAddress,
            Some("bob@example.com"),
            member,
            email
        ));
        assert!(!names_member(
            NameIdFormat::EmailAddress,
            Some(&id),
            member,
            None
        ));
        assert!(!names_member(
            NameIdFormat::Transient,
            Some(&id),
            member,
            email
        ));
        assert!(!names_member(NameIdFormat::Persistent, None, member, email));
    }
}
