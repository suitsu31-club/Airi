//! Conversions between the wire types of `app.connection.api` and the
//! domain types of the services. Every malformed value is
//! [`Error::InvalidInput`].

use crate::entities::db::application::{ApplicationEntity, ApplicationId};
use crate::entities::db::client_secret::ClientSecretEntity;
use crate::entities::db::consent::ConsentRow;
use crate::entities::db::oidc_client::{ClientType, ConsentPolicy};
use crate::entities::db::saml_attribute::{AttributeNameFormat, SamlAttributeEntity};
use crate::entities::db::saml_certificate::SamlCertificateState;
use crate::entities::db::saml_service_provider::{
    NameIdFormat, SamlServiceProviderEntity, SloBinding,
};
use crate::entities::db::signing_key::SigningKeyState;
use crate::entities::db::webhook_delivery::{DeliveryStatus, WebhookDeliveryEntity};
use crate::entities::db::webhook_endpoint::WebhookEndpointId;
use crate::services::application::{ApplicationView, ProtocolView};
use crate::services::oidc_metadata::ProviderEndpoints;
use crate::services::saml::ImportedServiceProvider;
use crate::services::saml_certificate::SamlCertificateView;
use crate::services::signing_key::SigningKeyView;
use crate::services::spec::{OidcClientSpec, ProxySpec, SamlAttributeSpec, SamlSpec};
use crate::services::webhook::EndpointView;
use crate::utils::saml::{certificate_pem, sha256_fingerprint};
use crate::utils::signing_key::ALGORITHM;
use app_protobuf::connection::api as pb;
use app_protobuf::membership::api as mpb;
use base::Error;
use base::rpc::convert::{timestamp, uuid};
use membership::services::page::{Page, PageRequest};

/// An application ID string.
pub(super) fn application_id(text: &str) -> Result<ApplicationId, Error> {
    uuid(text).map(ApplicationId)
}

/// A webhook endpoint ID string.
pub(super) fn webhook_endpoint_id(text: &str) -> Result<WebhookEndpointId, Error> {
    uuid(text).map(WebhookEndpointId)
}

/// The page a request asks for; an unset page is the first page of the
/// default size, an empty token the first page.
pub(super) fn page(page: Option<&mpb::PageRequest>) -> Result<PageRequest, Error> {
    let Some(page) = page else {
        return Ok(PageRequest::default());
    };
    let after = match page.page_token.as_str() {
        "" => None,
        token => Some(uuid(token)?),
    };
    Ok(PageRequest {
        size: page.page_size,
        after,
    })
}

/// The `next_page_token` of a page: the next `after`, or `""` on the last
/// page.
pub(super) fn next_page_token<T>(page: &Page<T>) -> String {
    page.next.map(|id| id.to_string()).unwrap_or_default()
}

/// A client type; unspecified is `InvalidInput`.
pub(super) fn client_type(value: i32) -> Result<ClientType, Error> {
    match pb::ClientType::try_from(value) {
        Ok(pb::ClientType::Confidential) => Ok(ClientType::Confidential),
        Ok(pb::ClientType::Public) => Ok(ClientType::Public),
        Ok(pb::ClientType::Unspecified) | Err(_) => Err(Error::InvalidInput),
    }
}

const fn client_type_proto(value: ClientType) -> pb::ClientType {
    match value {
        ClientType::Confidential => pb::ClientType::Confidential,
        ClientType::Public => pb::ClientType::Public,
    }
}

/// A consent policy; unspecified reads as explicit.
fn consent_policy(value: i32) -> Result<ConsentPolicy, Error> {
    match pb::ConsentPolicy::try_from(value) {
        Ok(pb::ConsentPolicy::Unspecified | pb::ConsentPolicy::Explicit) => {
            Ok(ConsentPolicy::Explicit)
        }
        Ok(pb::ConsentPolicy::FirstParty) => Ok(ConsentPolicy::FirstParty),
        Err(_) => Err(Error::InvalidInput),
    }
}

const fn consent_policy_proto(value: ConsentPolicy) -> pb::ConsentPolicy {
    match value {
        ConsentPolicy::Explicit => pb::ConsentPolicy::Explicit,
        ConsentPolicy::FirstParty => pb::ConsentPolicy::FirstParty,
    }
}

/// The settings of an OIDC client.
pub(super) fn oidc_spec(oidc: pb::OidcClientSettings) -> Result<OidcClientSpec, Error> {
    let group_filter = oidc
        .group_filter
        .iter()
        .map(|id| base::rpc::convert::uuid(id))
        .collect::<Result<_, _>>()?;
    Ok(OidcClientSpec {
        redirect_uris: oidc.redirect_uris,
        post_logout_redirect_uris: oidc.post_logout_redirect_uris,
        allowed_scopes: oidc.allowed_scopes,
        access_token_lifetime_secs: oidc.access_token_lifetime_secs,
        id_token_lifetime_secs: oidc.id_token_lifetime_secs,
        refresh_token_lifetime_secs: oidc.refresh_token_lifetime_secs,
        consent_policy: consent_policy(oidc.consent_policy)?,
        groups_claim: oidc.groups_claim,
        roles_claim: oidc.roles_claim,
        group_filter,
        profile_in_id_token: oidc.profile_in_id_token,
        backchannel_logout_uri: oidc.backchannel_logout_uri,
        require_pkce: oidc.require_pkce,
    })
}

/// The settings of a proxy application.
pub(super) fn proxy_spec(proxy: pb::ProxySettings) -> ProxySpec {
    ProxySpec { hosts: proxy.hosts }
}

/// A NameID format; unspecified reads as persistent.
fn saml_name_id_format(value: i32) -> Result<NameIdFormat, Error> {
    match pb::SamlNameIdFormat::try_from(value) {
        Ok(pb::SamlNameIdFormat::Unspecified | pb::SamlNameIdFormat::Persistent) => {
            Ok(NameIdFormat::Persistent)
        }
        Ok(pb::SamlNameIdFormat::EmailAddress) => Ok(NameIdFormat::EmailAddress),
        Ok(pb::SamlNameIdFormat::Transient) => Ok(NameIdFormat::Transient),
        Err(_) => Err(Error::InvalidInput),
    }
}

const fn saml_name_id_format_proto(value: NameIdFormat) -> pb::SamlNameIdFormat {
    match value {
        NameIdFormat::Persistent => pb::SamlNameIdFormat::Persistent,
        NameIdFormat::EmailAddress => pb::SamlNameIdFormat::EmailAddress,
        NameIdFormat::Transient => pb::SamlNameIdFormat::Transient,
    }
}

/// A single logout binding; unspecified reads as redirect.
fn saml_slo_binding(value: i32) -> Result<SloBinding, Error> {
    match pb::SamlSloBinding::try_from(value) {
        Ok(pb::SamlSloBinding::Unspecified | pb::SamlSloBinding::Redirect) => {
            Ok(SloBinding::Redirect)
        }
        Ok(pb::SamlSloBinding::Post) => Ok(SloBinding::Post),
        Err(_) => Err(Error::InvalidInput),
    }
}

const fn saml_slo_binding_proto(value: SloBinding) -> pb::SamlSloBinding {
    match value {
        SloBinding::Redirect => pb::SamlSloBinding::Redirect,
        SloBinding::Post => pb::SamlSloBinding::Post,
    }
}

/// An attribute name format.
fn saml_attribute_name_format(value: i32) -> Result<AttributeNameFormat, Error> {
    match pb::SamlAttributeNameFormat::try_from(value) {
        Ok(pb::SamlAttributeNameFormat::Unspecified) => Ok(AttributeNameFormat::Unspecified),
        Ok(pb::SamlAttributeNameFormat::Uri) => Ok(AttributeNameFormat::Uri),
        Ok(pb::SamlAttributeNameFormat::Basic) => Ok(AttributeNameFormat::Basic),
        Err(_) => Err(Error::InvalidInput),
    }
}

const fn saml_attribute_name_format_proto(
    value: AttributeNameFormat,
) -> pb::SamlAttributeNameFormat {
    match value {
        AttributeNameFormat::Unspecified => pb::SamlAttributeNameFormat::Unspecified,
        AttributeNameFormat::Uri => pb::SamlAttributeNameFormat::Uri,
        AttributeNameFormat::Basic => pb::SamlAttributeNameFormat::Basic,
    }
}

/// The settings of a SAML service provider.
pub(super) fn saml_spec(saml: pb::SamlSettings) -> Result<SamlSpec, Error> {
    let attributes = saml
        .attributes
        .into_iter()
        .map(|attribute| {
            Ok(SamlAttributeSpec {
                name: attribute.name,
                name_format: saml_attribute_name_format(attribute.name_format)?,
                source: attribute.source,
            })
        })
        .collect::<Result<_, Error>>()?;
    Ok(SamlSpec {
        entity_id: saml.entity_id,
        acs_urls: saml.acs_urls,
        name_id_format: saml_name_id_format(saml.name_id_format)?,
        attributes,
        sp_certificate: saml.sp_certificate,
        slo_url: saml.slo_url,
        slo_binding: saml_slo_binding(saml.slo_binding)?,
    })
}

/// The wire form of a stored service provider and its attributes.
fn saml_settings(
    provider: SamlServiceProviderEntity,
    attributes: Vec<SamlAttributeEntity>,
) -> pb::SamlSettings {
    pb::SamlSettings {
        entity_id: provider.entity_id,
        acs_urls: provider.acs_urls,
        name_id_format: saml_name_id_format_proto(provider.name_id_format).into(),
        attributes: attributes
            .into_iter()
            .map(|attribute| pb::SamlAttribute {
                name: attribute.name,
                name_format: saml_attribute_name_format_proto(attribute.name_format).into(),
                source: attribute.source.as_str().to_owned(),
            })
            .collect(),
        sp_certificate: provider.sp_certificate.as_deref().map(certificate_pem),
        slo_url: provider.slo_url,
        slo_binding: saml_slo_binding_proto(provider.slo_binding).into(),
    }
}

/// The wire form of the settings an SP metadata document gave, without
/// attributes.
pub(super) fn imported_saml(imported: ImportedServiceProvider) -> pb::SamlSettings {
    pb::SamlSettings {
        entity_id: imported.entity_id,
        acs_urls: imported.acs_urls,
        name_id_format: saml_name_id_format_proto(imported.name_id_format).into(),
        attributes: Vec::new(),
        sp_certificate: imported.sp_certificate.as_deref().map(certificate_pem),
        slo_url: imported.slo_url,
        slo_binding: saml_slo_binding_proto(imported.slo_binding).into(),
    }
}

/// A stored lifetime as the wire carries it; lifetimes are positive.
fn secs(value: i32) -> u32 {
    u32::try_from(value).unwrap_or(0)
}

/// The wire form of a client secret, without its value.
pub(super) fn client_secret(secret: ClientSecretEntity) -> pb::ClientSecret {
    pb::ClientSecret {
        id: secret.id.to_string(),
        created_at: Some(timestamp(secret.created_at)),
        expires_at: secret.expires_at.map(timestamp),
    }
}

/// The wire form of an application.
pub(super) fn application(view: ApplicationView) -> pb::Application {
    let ApplicationView {
        application,
        settings,
    } = view;
    let protocol = match settings {
        ProtocolView::Oidc { client, secrets } => pb::application::Protocol::Oidc(pb::OidcClient {
            client_id: application.id.0.to_string(),
            client_type: client_type_proto(client.client_type).into(),
            redirect_uris: client.redirect_uris,
            post_logout_redirect_uris: client.post_logout_redirect_uris,
            allowed_scopes: client.allowed_scopes,
            access_token_lifetime_secs: secs(client.access_token_lifetime_secs),
            id_token_lifetime_secs: secs(client.id_token_lifetime_secs),
            refresh_token_lifetime_secs: secs(client.refresh_token_lifetime_secs),
            consent_policy: consent_policy_proto(client.consent_policy).into(),
            secrets: secrets.into_iter().map(client_secret).collect(),
            groups_claim: client.groups_claim,
            roles_claim: client.roles_claim,
            group_filter: client
                .group_filter
                .iter()
                .map(ToString::to_string)
                .collect(),
            profile_in_id_token: client.profile_in_id_token,
            backchannel_logout_uri: client.backchannel_logout_uri,
            require_pkce: client.require_pkce,
        }),
        ProtocolView::Proxy { hosts } => {
            pb::application::Protocol::Proxy(pb::ProxySettings { hosts })
        }
        ProtocolView::Saml {
            provider,
            attributes,
        } => pb::application::Protocol::Saml(saml_settings(provider, attributes)),
    };
    pb::Application {
        id: application.id.0.to_string(),
        name: application.name,
        icon_url: application.icon_url,
        launch_url: application.launch_url,
        protocol: Some(protocol),
        created_at: Some(timestamp(application.created_at)),
        updated_at: Some(timestamp(application.updated_at)),
    }
}

/// The wire form of where relying parties and reverse proxies find this
/// provider.
pub(super) fn provider_info(endpoints: ProviderEndpoints) -> pb::ProviderInfo {
    pb::ProviderInfo {
        issuer: endpoints.issuer,
        discovery_url: endpoints.discovery_url,
        jwks_uri: endpoints.jwks_uri,
        authorization_endpoint: endpoints.authorization_endpoint,
        scopes_supported: endpoints.scopes_supported,
        userinfo_endpoint: endpoints.userinfo_endpoint,
        end_session_endpoint: endpoints.end_session_endpoint,
        forward_auth_endpoint: endpoints.forward_auth_endpoint,
        forward_auth_nginx_endpoint: endpoints.forward_auth_nginx_endpoint,
        saml_entity_id: endpoints.saml_entity_id,
        saml_metadata_url: endpoints.saml_metadata_url,
        saml_sso_url: endpoints.saml_sso_url,
        saml_slo_url: endpoints.saml_slo_url,
    }
}

/// The wire form of an application a member may launch.
pub(super) fn launchable_application(application: ApplicationEntity) -> pb::LaunchableApplication {
    pb::LaunchableApplication {
        id: application.id.0.to_string(),
        name: application.name,
        icon_url: application.icon_url,
        launch_url: application.launch_url,
    }
}

/// The wire form of a member's consent.
pub(super) fn consent(row: ConsentRow) -> pb::Consent {
    pb::Consent {
        application_id: row.application_id.0.to_string(),
        application_name: row.application_name,
        icon_url: row.icon_url,
        scopes: row.scopes,
        granted_at: Some(timestamp(row.granted_at)),
    }
}

const fn signing_key_state(state: SigningKeyState) -> pb::SigningKeyState {
    match state {
        SigningKeyState::Pending => pb::SigningKeyState::Pending,
        SigningKeyState::Active => pb::SigningKeyState::Active,
        SigningKeyState::Retiring => pb::SigningKeyState::Retiring,
        SigningKeyState::Retired => pb::SigningKeyState::Retired,
    }
}

/// The wire form of a signing key.
pub(super) fn signing_key(key: SigningKeyView) -> pb::SigningKey {
    pb::SigningKey {
        id: key.id.to_string(),
        state: signing_key_state(key.state).into(),
        algorithm: ALGORITHM.to_owned(),
        created_at: Some(timestamp(key.created_at)),
        activated_at: key.activated_at.map(timestamp),
        activates_at: key.activates_at.map(timestamp),
        retire_at: key.retire_at.map(timestamp),
        retired_at: key.retired_at.map(timestamp),
    }
}

const fn saml_certificate_state(state: SamlCertificateState) -> pb::SamlCertificateState {
    match state {
        SamlCertificateState::Pending => pb::SamlCertificateState::Pending,
        SamlCertificateState::Active => pb::SamlCertificateState::Active,
        SamlCertificateState::Retired => pb::SamlCertificateState::Retired,
    }
}

/// The wire form of a SAML signing certificate.
pub(super) fn saml_certificate(view: SamlCertificateView) -> pb::SamlCertificate {
    pb::SamlCertificate {
        id: view.id.to_string(),
        state: saml_certificate_state(view.state).into(),
        certificate_pem: certificate_pem(&view.certificate),
        sha256_fingerprint: sha256_fingerprint(&view.certificate),
        not_after: Some(timestamp(view.not_after)),
        created_at: Some(timestamp(view.created_at)),
        activated_at: view.activated_at.map(timestamp),
        retired_at: view.retired_at.map(timestamp),
    }
}

/// The wire form of a webhook endpoint, without its secret.
pub(super) fn webhook_endpoint(endpoint: EndpointView) -> pb::WebhookEndpoint {
    pb::WebhookEndpoint {
        id: endpoint.id.0.to_string(),
        url: endpoint.url,
        event_types: endpoint.event_types,
        enabled: endpoint.enabled,
        disabled_at: endpoint.disabled_at.map(timestamp),
        created_at: Some(timestamp(endpoint.created_at)),
        updated_at: Some(timestamp(endpoint.updated_at)),
    }
}

const fn delivery_status(status: DeliveryStatus) -> pb::WebhookDeliveryStatus {
    match status {
        DeliveryStatus::Pending => pb::WebhookDeliveryStatus::Pending,
        DeliveryStatus::Delivered => pb::WebhookDeliveryStatus::Delivered,
        DeliveryStatus::Failed => pb::WebhookDeliveryStatus::Failed,
    }
}

/// A stored count as the wire carries it; counts are not negative.
fn unsigned(value: i32) -> u32 {
    u32::try_from(value).unwrap_or(0)
}

/// The wire form of a webhook delivery.
pub(super) fn webhook_delivery(delivery: WebhookDeliveryEntity) -> pb::WebhookDelivery {
    pb::WebhookDelivery {
        endpoint_id: delivery.endpoint_id.0.to_string(),
        event_id: delivery.event_id.to_string(),
        event_type: delivery.event_type,
        payload: delivery.payload,
        status: delivery_status(delivery.status).into(),
        attempts: unsigned(delivery.attempts),
        next_attempt_at: delivery.next_attempt_at.map(timestamp),
        last_attempt_at: delivery.last_attempt_at.map(timestamp),
        response_status: delivery.response_status.map(unsigned),
        duration_ms: delivery.duration_ms.map(unsigned),
        error: delivery.error,
        created_at: Some(timestamp(delivery.created_at)),
    }
}
