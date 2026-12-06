//! The `api` class: the gRPC services of `app.connection.api`.
//!
//! - [`ApplicationRpc`] — `ApplicationService` and `ClientSecretService`;
//! - [`SigningKeyRpc`] — `SigningKeyService`;
//! - [`SamlCertificateRpc`] — `SamlCertificateService`;
//! - [`PortalRpc`] — `PortalService`;
//! - [`WebhookRpc`] — `WebhookService`.
//!
//! Every handler runs the sequence of `membership`'s: `base::rpc::caller`,
//! decode, [`base::rpc::guard`], then the service.

mod application;
mod convert;
mod portal;
mod saml_certificate;
mod signing_key;
mod webhook;

pub use application::ApplicationRpc;
pub use portal::PortalRpc;
pub use saml_certificate::SamlCertificateRpc;
pub use signing_key::SigningKeyRpc;
pub use webhook::WebhookRpc;
