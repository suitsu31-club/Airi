# SAML 2.0

Sign members in to an application that speaks SAML 2.0: Airi is the identity
provider (IdP), the application the service provider (SP). The application's
access rule decides who may sign in, as for an OIDC application.

## How it works

Airi serves these endpoints on `app-server`'s
[HTTP listener](https://github.com/suitsu31-club/Airi/blob/main/bin/app-server/README.md#http-listener). `{issuer}` below is
Airi's issuer URL, the listener's public URL.

| Endpoint | For |
| --- | --- |
| `{issuer}/saml/metadata` | The IdP metadata. Its URL is also the IdP's entity ID. |
| `{issuer}/saml/sso` | Single sign-on: an `AuthnRequest` over HTTP-Redirect or HTTP-POST. |
| `{issuer}/saml/slo` | Single logout: a `LogoutRequest` over HTTP-Redirect or HTTP-POST. |

Sign-on is started by the service provider. Airi does not start it itself
(no IdP-initiated sign-on).

```mermaid
sequenceDiagram
    participant B as Browser
    participant S as Service provider
    participant A as Airi HTTP listener
    participant W as Airi web origin

    B->>S: open the application
    S-->>B: redirect or form: AuthnRequest
    B->>A: /saml/sso
    Note over B,W: signed out: the sign-in page,<br/>not admitted: the "no access" page
    A-->>B: a page that posts the Response
    B->>S: POST the assertion consumer service
    S-->>B: the application, signed in
```

The member signs in on the web origin exactly as for an OIDC application, and
the same access rule is checked. When they are signed in and admitted
already, the response goes back at once, without a page.

### What a sign-on request may ask

| In the `AuthnRequest` | Airi's answer |
| --- | --- |
| No signature | Accepted. |
| A signature | Verified against the SP certificate registered for the application. Refused when none is registered. |
| `AssertionConsumerServiceURL` | Must be one of the registered URLs, byte for byte. |
| `AssertionConsumerServiceIndex` | The position of a registered URL, from 0. |
| Neither | The first registered URL. |
| `ProtocolBinding` | HTTP-POST only. |
| `NameIDPolicy` `Format` | Must be `unspecified` or the application's NameID format; otherwise the status `InvalidNameIDPolicy`. |
| `ForceAuthn="true"` | The member signs in again. |
| `IsPassive="true"` | No page is shown: the status `NoPassive` when the member must sign in, `RequestDenied` when the access rule does not admit them. |
| `RequestedAuthnContext` | Answered with `unspecified`, `Password` or `PasswordProtectedTransport` when it lists one of them. An `exact` request (the default comparison) for anything else gets the status `NoAuthnContext`; another comparison gets `unspecified`. |
| `Subject` | Not supported: the status `RequestUnsupported`. |

A request Airi can't answer at the service provider (it can't be read, its
`Issuer` is no registered entity ID, or its assertion consumer service is not
registered) ends on an error page of the web origin: nothing is sent to a URL
that is not registered.

### The response

- It goes over HTTP-POST. The `Response` and the `Assertion` are both signed
  with RSA-SHA256, by the active
  [signing certificate](https://github.com/suitsu31-club/Airi/blob/main/modules/connection/README.md#rotating-the-signing-certificate).
- The assertion is valid for 5 minutes and names the service provider's
  entity ID as its audience.
- `RelayState` comes back unchanged.
- The NameID follows the application's NameID format:

  | Format | NameID |
  | --- | --- |
  | Persistent | The member ID (UUID): the `sub` of OIDC. |
  | Email address | The member's primary e-mail address. A member without one gets the status `InvalidNameIDPolicy`. |
  | Transient | A new random ID at every sign-on. |

- Each attribute the application lists carries one claim: `sub`, `name`,
  `preferred_username`, `email`, `email_verified`, `locale`, `groups` (group
  slugs) or `roles` (role names). An attribute whose claim has no value for
  the member is left out.
- A member who gives up on the "no access" page sends the service provider
  the status `RequestDenied`.

## Single logout

A service provider may sign a member out of Airi with a `LogoutRequest`. It
needs all three:

- its **signing certificate** registered for the application,
- a **signed** `LogoutRequest` (an unsigned one ends on the error page),
- a **single logout URL** registered for the application, with its binding:
  the signed `LogoutResponse` goes only there.

When the request's NameID names the member signed in to this browser
(persistent or e-mail address format), their Airi session ends at once.
Otherwise, and always for the transient format, the member is asked to
confirm first. Either way the service provider then gets its
`LogoutResponse`.

Ending the session ends the tokens issued in it and sends OIDC back-channel
logout tokens. Other SAML service providers are not told, and `SessionIndex`
is not looked at: the session that ends is the browser's.

## Creating a SAML application

1. In the admin console, open **Applications** and create an application with
   the **SAML** protocol.
2. Use **Import SP metadata** with the service provider's metadata document,
   or type the settings: the entity ID, the assertion consumer service URLs
   (the first is the default), the NameID format, the attributes, and
   optionally the SP's signing certificate and its single logout URL.
3. Check the NameID format: it must be the one the service provider asks for
   in its requests. The import takes the first format the metadata lists, and
   persistent when it lists none.
4. Give the service provider the **IdP metadata URL** shown after saving, or
   the entity ID, the SSO URL, the single logout URL and the certificate one
   by one.
5. Set its access rule. A new application admits only the administrator who
   created it.

## Requirements

- **The HTTP listener is on the web origin's host**, so the browser sends it
  the session cookie; see the
  [HTTP listener](https://github.com/suitsu31-club/Airi/blob/main/bin/app-server/README.md#http-listener).
- **A request posted from another site arrives without the session cookie**
  (`SameSite=Lax`). The member is then sent through the web origin, which
  sees the cookie, and goes on without signing in again.
- **Service providers pin the certificate.** After a
  [rotation](https://github.com/suitsu31-club/Airi/blob/main/modules/connection/README.md#rotating-the-signing-certificate),
  have them read the IdP metadata again.

## Trying it

[`compose.dev.yaml`](https://github.com/suitsu31-club/Airi/blob/main/compose.dev.yaml) has a test service provider,
[`saml-test-sp`](https://github.com/BeryJu/saml-test-sp), that shows the
NameID and the attributes it was given.

1. Start `app-server` and the dashboard as in the
   [quick start](quick-start.md), then the service provider, which
   reads the IdP metadata when it starts:

   ```sh
   docker compose -f compose.dev.yaml up -d saml-sp
   ```

2. In the admin console, open **Applications**, create an application, and
   use **Import SP metadata** with the output of:

   ```sh
   curl -s http://localhost:19009/saml/metadata
   ```

3. Set the **NameID format** to **Transient**. This service provider asks
   for transient NameIDs but lists no format in its metadata, so the import
   leaves persistent, and every sign-on would end with `InvalidNameIDPolicy`.
4. Add attributes if you like, one per line, for example `displayName name`
   and `mail email basic`. Save.
5. Give the application an access rule that admits you (as its creator you
   are admitted already).
6. Open <http://localhost:19009/>. Signed out, you get the sign-in page
   first. Then the service provider shows what it received: `sub` is the
   NameID, `attr` the attributes.

To check the endpoints without a browser:

```sh
curl -s http://localhost:8000/saml/metadata | grep -o SingleLogoutService | wc -l   # 2
```

Restart the container (`docker compose -f compose.dev.yaml restart saml-sp`)
whenever Airi's signing certificate changes, a fresh database included: it
keeps the certificate it read at start, and answers `Forbidden` to a response
signed with another. This service provider does not sign its requests, so it
can't try single logout.
