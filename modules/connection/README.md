# `connection` — applications and the protocols they speak

`connection` owns the applications members sign in to and the endpoints of
the protocols they speak: OpenID Connect, SAML 2.0 and forward-auth for
reverse proxies, plus outbound lifecycle webhooks. Who may use an
application is its access rule in `membership`.

## SAML 2.0

### Library: saml-rs

SAML is built on [saml-rs](https://crates.io/crates/saml-rs) 0.8, with
`default-features = false, features = ["crypto-aws-lc"]`. It was chosen
because:

- It is pure Rust: no libxml2, xmlsec1, libclang or OpenSSL at build time or
  in the distroless image. The workspace already avoids OpenSSL (lettre,
  webauthn-rs).
- XML-DSig goes through bergshamra on AWS-LC, the provider rustls and the
  OIDC signing keys already use.
- It rejects DOCTYPE and XXE, checks for signature wrapping, and bounds the
  inflation of HTTP-Redirect messages.
- It covers the IdP flows sign-on (#42) needs (`receive_sso`,
  `respond_sso`).
- `Credentials.additional_signing_certificates` fits the two-step
  certificate rollover below.

The alternatives weighed:

- `samael` with xmlsec: C libraries and OpenSSL in the build and the image.
- bergshamra alone: the SAML protocol XML would be ours to write, and that is
  where SAML bugs come from.

The risks: saml-rs is pre-1.0 and has not been audited externally. It is
pinned to `0.8`; read its changelog and conformance notes on every upgrade.
The `crypto-aws-lc` build signs RSA-SHA256 and does not sign RSA-SHA1.

### Service providers

An application whose protocol is SAML is a service provider: its entity ID,
1–20 HTTP-POST assertion consumer service URLs (the first is the default),
the NameID format (persistent, email address or transient), the attributes
released to it (each an attribute name, the OIDC claim it carries and an
optional name format) and, optionally, its signing certificate. The rules are
in [`services/spec.rs`](src/services/spec.rs). An entity ID belongs to one
application only.

An administrator may import the SP's metadata instead of typing it
(`ApplicationService.ImportSamlMetadata`, or *Import SP metadata* in the
admin console). The document must describe one entity, at most 256 KiB. It
fills in the entity ID, the default HTTP-POST assertion consumer service
only, the first NameID format this provider issues (persistent if none) and
the first signing certificate. Nothing is stored until the form is saved, and
the usual rules apply then. Add other assertion consumer services by hand.

### IdP metadata

`{issuer}/saml/metadata` is both the URL of the IdP metadata and the IdP's
entity ID. The document lists:

- the SSO endpoint `{issuer}/saml/sso`, for HTTP-Redirect and HTTP-POST
  (served by #42);
- the NameID formats persistent, email address and transient;
- the active signing certificate, then the pending one during a rotation.

It is unsigned, cached for 60 s in Redis, and may be cached for 5 minutes
over HTTP.

### Rotating the signing certificate

Most service providers read the IdP metadata once and pin its certificate,
so a rotation is manual and has two steps:

1. Admin console → Signing keys → SAML signing certificates → *Start
   rotation* (or `SamlCertificateService.StartSamlCertificateRotation`).
2. The pending certificate is in the metadata now. Wait at least 5 minutes
   for caches.
3. Give every service provider that pins certificates the new one: its PEM
   or its fingerprint, or have it re-import the metadata.
4. *Activate* it. Every assertion is signed with the new certificate from
   then on; the old one is retired, loses its private key and leaves the
   metadata.
5. To abandon the rotation, *Cancel rotation* before step 4. The pending
   certificate is deleted.

Certificates are self-signed RSA-2048, valid for 10 years, and never rotate
by themselves. Rotate when the private key may have leaked, or before
notAfter. The first certificate is created the first time one is needed.
