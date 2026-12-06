//! SAML 2.0, built on saml-rs: the IdP metadata this provider publishes
//! ([`idp_metadata`], [`RenderSamlMetadata`]) and the import of a service
//! provider's metadata into settings to review ([`import_sp_metadata`]).
//! Sign-on is [`saml_sso`](crate::services::saml_sso), single logout
//! [`saml_slo`](crate::services::saml_slo).

use crate::config::{ApplicationConnectionConfig, Issuer};
use crate::entities::db::saml_service_provider::{NameIdFormat, SloBinding};
use crate::entities::redis::document::SAML_METADATA_DOCUMENT;
use crate::services::cached_document;
use crate::services::saml_certificate::{PublishedSamlCertificates, SamlCertificateService};
use crate::utils::saml::{certificate_base64, certificate_der};
use anyhow::anyhow;
use base::Error;
use base::entities::redis::RedisDb;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use saml_rs::constants::{Binding, CertUse};
use saml_rs::metadata::{Endpoint, IdpMetadataConfig, generate_idp_metadata};
use saml_rs::{MetadataTrustPolicy, SamlError, SpDescriptor};
use wakuwaku::entity::ReadWrite;

/// The IdP metadata's path under the issuer; its URL is also the IdP's
/// entity ID.
pub const SAML_METADATA_PATH: &str = "/saml/metadata";
/// The single sign-on endpoint's path under the issuer.
pub const SAML_SSO_PATH: &str = "/saml/sso";
/// The single logout endpoint's path under the issuer.
pub const SAML_SLO_PATH: &str = "/saml/slo";

/// The largest SP metadata document imported, in bytes (256 KiB).
pub const MAX_METADATA_BYTES: usize = 262_144;

/// The entity ID of the IdP whose issuer is `issuer`: its metadata URL.
pub fn idp_entity_id(issuer: &Issuer) -> String {
    issuer.endpoint(SAML_METADATA_PATH)
}

/// The URN of a NameID format.
pub const fn name_id_format_urn(format: NameIdFormat) -> &'static str {
    match format {
        NameIdFormat::Persistent => "urn:oasis:names:tc:SAML:2.0:nameid-format:persistent",
        NameIdFormat::EmailAddress => "urn:oasis:names:tc:SAML:1.1:nameid-format:emailAddress",
        NameIdFormat::Transient => "urn:oasis:names:tc:SAML:2.0:nameid-format:transient",
    }
}

/// The NameID format whose URN is `urn`, if it is one this provider
/// issues.
fn name_id_format_of(urn: &str) -> Option<NameIdFormat> {
    [
        NameIdFormat::Persistent,
        NameIdFormat::EmailAddress,
        NameIdFormat::Transient,
    ]
    .into_iter()
    .find(|format| name_id_format_urn(*format) == urn)
}

/// What an SP metadata document says about the service provider, before
/// the rules of [`check_spec`](crate::services::spec::check_spec).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedServiceProvider {
    pub entity_id: String,
    /// The default HTTP-POST assertion consumer service only.
    pub acs_urls: Vec<String>,
    /// The first format listed that this provider issues; persistent if
    /// none is.
    pub name_id_format: NameIdFormat,
    /// DER of the first signing certificate, if any.
    pub sp_certificate: Option<Vec<u8>>,
    /// Where logout responses go: the HTTP-Redirect `SingleLogoutService`,
    /// else the HTTP-POST one, if any.
    pub slo_url: Option<String>,
    /// The binding `slo_url` takes; redirect without one.
    pub slo_binding: SloBinding,
}

/// Read an SP metadata document of one entity, at most
/// [`MAX_METADATA_BYTES`]. Signed or not, its signature is not checked: an
/// administrator reviews the settings before saving them. Every failure is
/// `InvalidInput`, including a document without an HTTP-POST assertion
/// consumer service (responses go over HTTP-POST only).
pub fn import_sp_metadata(xml: &str) -> Result<ImportedServiceProvider, Error> {
    if xml.len() > MAX_METADATA_BYTES {
        return Err(Error::InvalidInput);
    }
    let provider =
        SpDescriptor::from_metadata_xml(xml, MetadataTrustPolicy::UnsignedForCompatibility)
            .map_err(|error: SamlError| {
                tracing::debug!(%error, "refused SP metadata");
                Error::InvalidInput
            })?;
    let metadata = provider.metadata();
    let acs_url = metadata
        .get_assertion_consumer_service(Binding::Post)
        .ok_or(Error::InvalidInput)?;
    let name_id_format = metadata
        .get_name_id_format()
        .iter()
        .find_map(|urn| name_id_format_of(urn))
        .unwrap_or(NameIdFormat::Persistent);
    let sp_certificate = metadata
        .x509_certificates(CertUse::Signing)
        .first()
        .map(|text| certificate_der(text))
        .transpose()?;
    let (slo_url, slo_binding) = [
        (Binding::Redirect, SloBinding::Redirect),
        (Binding::Post, SloBinding::Post),
    ]
    .into_iter()
    .find_map(|(binding, stored)| {
        metadata
            .get_single_logout_response_service(binding)
            .map(|url| (Some(url), stored))
    })
    .unwrap_or((None, SloBinding::Redirect));
    Ok(ImportedServiceProvider {
        entity_id: provider.entity_id().as_str().to_owned(),
        acs_urls: vec![acs_url],
        name_id_format,
        sp_certificate,
        slo_url,
        slo_binding,
    })
}

/// The IdP metadata of `issuer`, unsigned, publishing `certificates` (DER)
/// for signing in the order given.
pub fn idp_metadata(issuer: &Issuer, certificates: &[Vec<u8>]) -> Result<String, Error> {
    let sso = issuer.endpoint(SAML_SSO_PATH);
    let slo = issuer.endpoint(SAML_SLO_PATH);
    generate_idp_metadata(&IdpMetadataConfig {
        entity_id: idp_entity_id(issuer),
        signing_certs: certificates
            .iter()
            .map(|der| certificate_base64(der))
            .collect(),
        name_id_format: [
            NameIdFormat::Persistent,
            NameIdFormat::EmailAddress,
            NameIdFormat::Transient,
        ]
        .map(|format| name_id_format_urn(format).to_owned())
        .to_vec(),
        single_sign_on_service: vec![
            Endpoint::new(Binding::Redirect, sso.clone()),
            Endpoint::new(Binding::Post, sso),
        ],
        single_logout_service: vec![
            Endpoint::new(Binding::Redirect, slo.clone()),
            Endpoint::new(Binding::Post, slo),
        ],
        want_authn_requests_signed: false,
        ..Default::default()
    })
    .map_err(|error| Error::Io(anyhow!("could not render the SAML metadata: {error}")))
}

/// Renders and caches the IdP metadata.
#[derive(Clone)]
pub struct SamlMetadataService {
    config: ConfigLoader,
    redis: RedisDb<ReadWrite>,
    certificates: SamlCertificateService,
}

impl SamlMetadataService {
    pub const fn new(
        config: ConfigLoader,
        redis: RedisDb<ReadWrite>,
        certificates: SamlCertificateService,
    ) -> Self {
        Self {
            config,
            redis,
            certificates,
        }
    }
}

/// The IdP metadata document, with every published certificate.
pub struct RenderSamlMetadata;

impl Processor<RenderSamlMetadata> for SamlMetadataService {
    type Output = String;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: RenderSamlMetadata) -> Result<String, Error> {
        cached_document(&self.redis, SAML_METADATA_DOCUMENT, async {
            let config = self
                .config
                .process(LoadConfig::<ApplicationConnectionConfig>::new())
                .await?;
            let certificates = self.certificates.process(PublishedSamlCertificates).await?;
            idp_metadata(&config.issuer, &certificates)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::saml::self_signed_certificate;
    use crate::utils::signing_key::generate_rsa_key;
    use saml_rs::{EntityId, IdpDescriptor};
    use time::macros::datetime;

    fn certificate() -> Vec<u8> {
        let pkcs8 = generate_rsa_key().unwrap();
        self_signed_certificate(&pkcs8, datetime!(2026-12-01 00:00))
            .unwrap()
            .0
    }

    /// An `EntityDescriptor` of a service provider whose signing
    /// certificate is `der` and whose assertion consumer services are
    /// `acs`.
    fn entity(entity_id: &str, der: &[u8], acs: &str) -> String {
        let base64 = certificate_base64(der);
        let (head, tail) = base64.split_at(64);
        format!(
            r#"<md:EntityDescriptor xmlns:md="urn:oasis:names:tc:SAML:2.0:metadata" xmlns:ds="http://www.w3.org/2000/09/xmldsig#" entityID="{entity_id}">
  <md:SPSSODescriptor protocolSupportEnumeration="urn:oasis:names:tc:SAML:2.0:protocol">
    <md:KeyDescriptor use="signing">
      <ds:KeyInfo><ds:X509Data><ds:X509Certificate>{head}
{tail}</ds:X509Certificate></ds:X509Data></ds:KeyInfo>
    </md:KeyDescriptor>
    <md:NameIDFormat>urn:oasis:names:tc:SAML:1.1:nameid-format:unspecified</md:NameIDFormat>
    <md:NameIDFormat>urn:oasis:names:tc:SAML:1.1:nameid-format:emailAddress</md:NameIDFormat>
    {acs}
  </md:SPSSODescriptor>
</md:EntityDescriptor>"#
        )
    }

    const REDIRECT_ACS: &str = r#"<md:AssertionConsumerService Binding="urn:oasis:names:tc:SAML:2.0:bindings:HTTP-Redirect" Location="https://sp.example.com/acs/redirect" index="0"/>"#;
    const POST_ACS: &str = r#"<md:AssertionConsumerService Binding="urn:oasis:names:tc:SAML:2.0:bindings:HTTP-POST" Location="https://sp.example.com/acs" index="1"/>"#;

    fn fixture(der: &[u8]) -> String {
        entity(
            "https://sp.example.com/metadata",
            der,
            &format!("{REDIRECT_ACS}\n    {POST_ACS}"),
        )
    }

    #[test]
    fn sp_metadata_imports_its_entity_id_post_acs_name_id_format_and_certificate() {
        let der = certificate();
        let imported = import_sp_metadata(&fixture(&der)).unwrap();
        assert_eq!(
            imported,
            ImportedServiceProvider {
                entity_id: "https://sp.example.com/metadata".to_owned(),
                acs_urls: vec!["https://sp.example.com/acs".to_owned()],
                name_id_format: NameIdFormat::EmailAddress,
                sp_certificate: Some(der),
                slo_url: None,
                slo_binding: SloBinding::Redirect,
            }
        );
    }

    const REDIRECT_SLO: &str = r#"<md:SingleLogoutService Binding="urn:oasis:names:tc:SAML:2.0:bindings:HTTP-Redirect" Location="https://sp.example.com/slo/redirect"/>"#;
    const POST_SLO: &str = r#"<md:SingleLogoutService Binding="urn:oasis:names:tc:SAML:2.0:bindings:HTTP-POST" Location="https://sp.example.com/slo/post"/>"#;

    #[test]
    fn sp_metadata_imports_its_single_logout_service_preferring_redirect() {
        let der = certificate();
        let import = |endpoints: &str| {
            let imported =
                import_sp_metadata(&entity("https://sp.example.com/metadata", &der, endpoints))
                    .unwrap();
            (imported.slo_url, imported.slo_binding)
        };
        assert_eq!(
            import(&format!("{POST_SLO}\n    {POST_ACS}")),
            (
                Some("https://sp.example.com/slo/post".to_owned()),
                SloBinding::Post
            )
        );
        assert_eq!(
            import(&format!("{POST_SLO}\n    {REDIRECT_SLO}\n    {POST_ACS}")),
            (
                Some("https://sp.example.com/slo/redirect".to_owned()),
                SloBinding::Redirect
            )
        );
    }

    #[test]
    fn metadata_of_two_entities_is_refused() {
        let der = certificate();
        let xml = format!(
            r#"<md:EntitiesDescriptor xmlns:md="urn:oasis:names:tc:SAML:2.0:metadata">{}{}</md:EntitiesDescriptor>"#,
            entity("https://a.example.com/metadata", &der, POST_ACS),
            entity("https://b.example.com/metadata", &der, POST_ACS),
        );
        assert!(matches!(import_sp_metadata(&xml), Err(Error::InvalidInput)));
    }

    #[test]
    fn metadata_without_a_post_acs_is_refused() {
        let xml = entity(
            "https://sp.example.com/metadata",
            &certificate(),
            REDIRECT_ACS,
        );
        assert!(matches!(import_sp_metadata(&xml), Err(Error::InvalidInput)));
    }

    #[test]
    fn a_doctype_is_refused() {
        let xml = format!(
            "<!DOCTYPE md:EntityDescriptor [<!ENTITY acs \"https://sp.example.com/acs\">]>\n{}",
            fixture(&certificate())
        );
        assert!(matches!(import_sp_metadata(&xml), Err(Error::InvalidInput)));
    }

    #[test]
    fn oversized_metadata_is_refused() {
        let xml = format!(
            "{}<!--{}-->",
            fixture(&certificate()),
            "x".repeat(MAX_METADATA_BYTES)
        );
        assert!(matches!(import_sp_metadata(&xml), Err(Error::InvalidInput)));
    }

    #[test]
    fn idp_metadata_publishes_the_certificates_in_order_and_both_bindings_of_each_endpoint() {
        let issuer = Issuer::try_from("https://id.example.com".to_owned()).unwrap();
        let active = certificate();
        let pending = certificate();
        let xml = idp_metadata(&issuer, &[active.clone(), pending.clone()]).unwrap();
        assert!(xml.contains(r#"entityID="https://id.example.com/saml/metadata""#));
        let active_at = xml.find(&certificate_base64(&active)).unwrap();
        let pending_at = xml.find(&certificate_base64(&pending)).unwrap();
        assert!(active_at < pending_at);
        for binding in [Binding::Redirect, Binding::Post] {
            assert!(xml.contains(binding.urn()), "{}", binding.urn());
        }
        for endpoint in ["sso", "slo"] {
            assert_eq!(
                xml.matches(&format!(
                    r#"Location="https://id.example.com/saml/{endpoint}""#
                ))
                .count(),
                2,
                "{endpoint}"
            );
        }
        IdpDescriptor::from_metadata_xml_for(
            EntityId::try_new("https://id.example.com/saml/metadata").unwrap(),
            &xml,
            MetadataTrustPolicy::UnsignedForCompatibility,
        )
        .unwrap();
    }
}
