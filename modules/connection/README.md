# `connection` — applications and the protocols they speak

`connection` owns the applications members sign in to and the endpoints of
the protocols they speak: OpenID Connect, SAML 2.0 and forward-auth for
reverse proxies, plus outbound lifecycle webhooks. Who may use an
application is its access rule in `membership`.

## Depends on / used by

`connection` depends on `auth` (the browser's session and its
authentication), on `membership` (the access rule of each application, the
claims of a member, permission checks) and on `base`. `notification`
depends on it, to tell administrators when a webhook endpoint is disabled.
`connection` also consumes `auth`'s `SessionRevoked`, for back-channel
logout, and `membership`'s member, group and grant events, for webhooks.

```
connection → auth → membership → base
connection → membership
notification → connection
```

## OpenID Connect

`app-server`'s `http` worker serves the provider's endpoints
([`rpc/http/mod.rs`](src/rpc/http/mod.rs)). Paths are relative to the
listener root; the discovery document lists the URLs under the issuer
(`@connection/application_connection` `issuer`).

| Method       | Path                                | Serves                     |
| ------------ | ----------------------------------- | -------------------------- |
| `GET`        | `/.well-known/openid-configuration` | the discovery document     |
| `GET`        | `/jwks`                             | the JWKS document          |
| `GET`/`POST` | `/authorize`                        | the authorization endpoint |
| `POST`       | `/token`                            | the token endpoint         |
| `GET`/`POST` | `/userinfo`                         | the userinfo endpoint      |
| `POST`       | `/revoke`                           | the revocation endpoint    |
| `POST`       | `/introspect`                       | the introspection endpoint |
| `GET`/`POST` | `/end_session`                      | the end-session endpoint   |

An OIDC client has a per-application setting `require_pkce`, `true` by
default: an authorization request must carry a PKCE challenge with `S256`.
Only a confidential client may turn it off, for a relying party that cannot
send PKCE; a public client always needs PKCE. A client that is exempt but
sends a challenge is still held to it.

The OpenID conformance suite is run against the provider from
[`conformance/`](../../conformance/README.md): its Config OP and Basic OP
plans. The run is started by hand with `conformance/run.sh`.

## SAML 2.0

[`docs/saml.md`](../../docs/saml.md) is the operator's guide: what a sign-on
or logout request may ask and how it is answered. This section is about how
it is built.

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
- It covers the IdP flows sign-on and single logout need (`receive_sso`,
  `respond_sso`, `receive_slo`, `respond_slo`).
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
optional name format) and, optionally, its signing certificate and its
single logout URL with the binding that URL takes. The rules are in
[`services/spec.rs`](src/services/spec.rs). An entity ID belongs to one
application only.

An administrator may import the SP's metadata instead of typing it
(`ApplicationService.ImportSamlMetadata`, or *Import SP metadata* in the
admin console). The document must describe one entity, at most 256 KiB. It
fills in the entity ID, the default HTTP-POST assertion consumer service
only, the first NameID format this provider issues (persistent if none), the
first signing certificate and the single logout URL (the HTTP-Redirect one,
else the HTTP-POST one). Nothing is stored until the form is saved, and the
usual rules apply then. Add other assertion consumer services by hand.

### IdP metadata

`{issuer}/saml/metadata` is both the URL of the IdP metadata and the IdP's
entity ID. The document lists:

- the SSO endpoint `{issuer}/saml/sso` and the single logout endpoint
  `{issuer}/saml/slo`, each for HTTP-Redirect and HTTP-POST;
- the NameID formats persistent, email address and transient;
- the active signing certificate, then the pending one during a rotation.

It is unsigned, cached for 60 s in Redis, and may be cached for 5 minutes
over HTTP.

### Sign-on and single logout

Both protocols go through one gate,
[`services/interaction.rs`](src/services/interaction.rs): the same sign-in
rules and the same access rule admit a member to an OIDC client and to a
SAML service provider, and the same pages of the web frontend
(`/oauth/sign-in`, `/oauth/denied`, `/oauth/sign-out`) serve both. A request
ID's prefix tells them apart: `azr_` for OIDC, `smr_` for SAML.

- [`services/saml_message.rs`](src/services/saml_message.rs) holds every
  saml-rs call: reading a request, and writing the signed message that
  answers it. It does no I/O.
- [`services/saml_sso.rs`](src/services/saml_sso.rs) runs a sign-on request.
  While the member acts, the request waits in Redis as the bytes the browser
  sent, and is read again afterwards: a parsed request can't be stored. That
  is why replay and `IssueInstant` age are not checked.
- [`services/saml_slo.rs`](src/services/saml_slo.rs) runs a logout request.
  When the member must confirm, it writes a request of RP-initiated logout
  (`services/logout.rs`), whose page and RPCs then do the rest.
- A message that is ready only after a page waits in Redis (`smd_`, 11
  minutes, read once) for the browser to fetch it at `{issuer}/saml/deliver`.
  The page that posts it to the service provider allows its one script by
  hash in its content security policy.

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
