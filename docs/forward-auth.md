# Forward-auth

Protect a self-hosted tool that speaks no OIDC with Airi: your reverse proxy
asks Airi about every request, lets through the members the application's
access rule admits, and tells the tool who they are in request headers. Caddy,
Traefik and nginx are supported.

## How it works

Airi serves two endpoints on `app-server`'s
[HTTP listener](https://github.com/suitsu31-club/Airi/blob/main/bin/app-server/README.md#http-listener). `{issuer}` below is
Airi's issuer URL, the listener's public URL.

| Endpoint | For |
| --- | --- |
| `{issuer}/forward-auth/verify` | Caddy `forward_auth`, Traefik `forwardAuth` |
| `{issuer}/forward-auth/nginx` | nginx `auth_request` |

The proxy sends the endpoint every request to a protected host, with the
original `Cookie`, `Accept` and `Sec-Fetch-Mode` and these headers, which it
must set itself:

| Header | Value |
| --- | --- |
| `X-Forwarded-Proto` | `https` or `http` |
| `X-Forwarded-Host` | the original `Host`, port included |
| `X-Forwarded-Uri` | the original path and query |
| `X-Forwarded-Method` | the original method (optional, default `GET`) |

Missing Proto, Host or Uri is a `400`. Airi answers, always with
`Cache-Control: no-store`:

| Answer | When |
| --- | --- |
| `200` + [identity headers](#identity-headers) | The member holds a grant for this host and the access rule admits them. The proxy passes the request on. |
| `302` to the sign-in handshake | A browser navigation without a valid grant. |
| `401` | Any other request without a valid grant. |
| `403` | The host is protected by no application, or a request that is not a navigation comes from a member the rule no longer admits. |

A *browser navigation* is a `GET` or `HEAD` whose `Sec-Fetch-Mode` is
`navigate`, or which has no `Sec-Fetch-Mode` and accepts `text/html`.

The grant lives in a cookie on the protected host itself, set through a
redirect handshake with Airi's web origin:

```mermaid
sequenceDiagram
    participant B as Browser
    participant P as Proxy (app.example.com)
    participant A as Airi HTTP listener
    participant W as Airi web origin

    B->>P: GET /page
    P->>A: verify (X-Forwarded-*, Cookie)
    A-->>P: 302 {web_origin}/forward-auth?rd=…&state=…<br/>Set-Cookie: __Host-airi_proxy_state
    P-->>B: 302 (headers passed on)
    B->>W: GET /forward-auth?rd=…&state=…
    Note over B,W: signs in first if needed,<br/>no access ends on /forward-auth/denied
    W-->>B: 303 https://app.example.com/.airi/callback?code=…
    B->>P: GET /.airi/callback?code=…
    P->>A: verify (X-Forwarded-Uri: /.airi/callback?code=…)
    A-->>B: 302 https://app.example.com/page<br/>Set-Cookie: __Host-airi_proxy (state cookie cleared)
    B->>P: GET /page (Cookie: __Host-airi_proxy)
    P->>A: verify
    A-->>P: 200 Remote-User, Remote-Email, …
    P->>P: pass /page on to the tool, with the identity headers
```

1. A navigation without a grant gets `302` to
   `{web_origin}/forward-auth?rd=<original URL>&state=<state>`, with the
   state cookie `__Host-airi_proxy_state` (10 minutes) on the protected host.
2. The web origin signs the member in if needed. If the rule admits them, it
   sends the browser to `/.airi/callback?code=…` on the protected host;
   otherwise to the "no access" page `/forward-auth/denied`.
3. The proxy routes `/.airi/callback` to the endpoint, which recognises it by
   `X-Forwarded-Uri`. It redeems the code, sets the grant cookie
   `__Host-airi_proxy`, clears the state cookie and redirects to the original
   URL.

Both cookies are `Secure; HttpOnly; SameSite=Lax; Path=/`. The grant is a
session cookie and ends with the member's Airi session: signing out of Airi
signs out of every protected host (within the [30 s cache](#caching-and-revocation)).

`/.airi/` is reserved on every protected host: the tool behind the proxy
never sees `/.airi/callback`.

## Creating a proxy application

1. In the admin console, open **Applications** and create an application with
   the **Forward auth (proxy)** protocol.
2. List its hosts as browsers send `Host`: `app.example.com`, or
   `app.example.com:8443` for a port other than 80 and 443. One to 20 hosts per
   application; a host belongs to one application at most.
3. Set its access rule. A new application admits only the administrator who
   created it, as an OIDC application does.

A proxy application has no client secrets and no consent screen. It shows in
members' portal like any other application, and opens at its launch URL.

## Identity headers

On `200`, Airi answers with these headers, which the proxy copies onto the
request it passes to the tool. Values are UTF-8.

| Header | Value |
| --- | --- |
| `Remote-User` | Member ID (UUID). Stable: key accounts by this one. |
| `Remote-Username` | Username, if set. |
| `Remote-Name` | Display name, else username, if any. |
| `Remote-Email` | Verified primary e-mail address, if any. |
| `Remote-Groups` | Comma-separated slugs of the member's groups, if any. |

The tool trusts whatever arrives in these headers, so the proxy must remove
`Remote-*` headers the client sent, including the ones Airi leaves out for
this member. The configurations below do.

## Caching and revocation

Airi caches a positive decision for 30 s. A change to the access rule, the
member's session (sign-out, revocation) or their profile reaches the protected
tool within 30 s; requests in that window still pass with the old answer.
Denials are not cached.

## Requirements

- **https** for protected hosts, since the cookies are `Secure` and
  `__Host-`. `localhost`, `*.localhost` and loopback addresses work over plain
  http for development.
- **The proxy sets `X-Forwarded-*` itself** and never passes on the client's.
  A client that chose `X-Forwarded-Host` would be checked against another
  application's rule.
- **The proxy strips client `Remote-*` headers** (see
  [Identity headers](#identity-headers)).
- **The proxy routes `/.airi/callback` to the endpoint.** Caddy and Traefik
  do so already, since every request goes through forward-auth and a non-2xx
  answer goes back to the browser with its headers. nginx needs a location
  for it.

## Configurations

`id.example.com` is Airi's issuer, `app.example.com` the protected host,
`app:8080` the tool. If the issuer has a path, prefix the endpoint path with
it.

### Caddy

```caddyfile
app.example.com {
	# `route` keeps this order: by default Caddy runs `forward_auth` before
	# `request_header`, which would then strip the headers Airi set.
	route {
		# Clients never supply identity headers.
		request_header -Remote-*

		forward_auth https://id.example.com {
			uri /forward-auth/verify
			# The Host Airi's own front proxy expects; the original one
			# goes in X-Forwarded-Host.
			header_up Host {upstream_hostport}
			copy_headers Remote-User Remote-Username Remote-Name Remote-Email Remote-Groups
		}

		reverse_proxy app:8080
	}
}
```

`forward_auth` sends `X-Forwarded-Method` and `X-Forwarded-Uri`, and
`reverse_proxy` sets `X-Forwarded-Proto` and `X-Forwarded-Host`, ignoring the
client's unless it comes from `trusted_proxies`. A non-2xx answer, the
handshake's `302` and `Set-Cookie` included, goes back to the client as is.

### Traefik

File provider (dynamic configuration):

```yaml
http:
  middlewares:
    airi:
      forwardAuth:
        address: https://id.example.com/forward-auth/verify
        # Traefik sets X-Forwarded-* from the request itself.
        trustForwardHeader: false
        # Replaced on the request, and removed when Airi leaves one out.
        authResponseHeaders:
          - Remote-User
          - Remote-Username
          - Remote-Name
          - Remote-Email
          - Remote-Groups

  routers:
    app:
      rule: Host(`app.example.com`)
      entryPoints: [websecure]
      middlewares: [airi]
      service: app
      tls:
        certResolver: letsencrypt

  services:
    app:
      loadBalancer:
        servers:
          - url: http://app:8080
```

Docker labels:

```yaml
services:
  app:
    image: example/app
    labels:
      - traefik.enable=true
      - traefik.http.routers.app.rule=Host(`app.example.com`)
      - traefik.http.routers.app.entrypoints=websecure
      - traefik.http.routers.app.tls.certresolver=letsencrypt
      - traefik.http.routers.app.middlewares=airi
      - traefik.http.middlewares.airi.forwardauth.address=https://id.example.com/forward-auth/verify
      - traefik.http.middlewares.airi.forwardauth.trustForwardHeader=false
      - traefik.http.middlewares.airi.forwardauth.authResponseHeaders=Remote-User,Remote-Username,Remote-Name,Remote-Email,Remote-Groups
      - traefik.http.services.app.loadbalancer.server.port=8080
```

A non-2xx answer goes back to the client with its headers, `Location` and
`Set-Cookie` included.

### nginx

nginx needs the [`auth_request`](https://nginx.org/en/docs/http/ngx_http_auth_request_module.html)
module (in the official packages and images). `auth_request` accepts only
2xx, 401 and 403 from the subrequest, so its endpoint,
`/forward-auth/nginx`, turns every redirect into a `401` with the same
`Location` and `Set-Cookie`, and nginx sends the browser on itself.

```nginx
server {
    listen 443 ssl;
    server_name app.example.com;
    # ssl_certificate …;

    location / {
        auth_request /.airi/auth;

        # The member, as Airi answered it. A header Airi omits stays empty.
        auth_request_set $airi_user     $upstream_http_remote_user;
        auth_request_set $airi_username $upstream_http_remote_username;
        auth_request_set $airi_name     $upstream_http_remote_name;
        auth_request_set $airi_email    $upstream_http_remote_email;
        auth_request_set $airi_groups   $upstream_http_remote_groups;
        # The sign-in handshake, when Airi answers 401 to a navigation.
        auth_request_set $airi_location   $upstream_http_location;
        auth_request_set $airi_set_cookie $upstream_http_set_cookie;
        error_page 401 = @airi_signin;

        # Always overwrite the client's values; an empty value removes the
        # header.
        proxy_set_header Remote-User     $airi_user;
        proxy_set_header Remote-Username $airi_username;
        proxy_set_header Remote-Name     $airi_name;
        proxy_set_header Remote-Email    $airi_email;
        proxy_set_header Remote-Groups   $airi_groups;

        proxy_set_header Host $http_host;
        proxy_pass http://app:8080;
    }

    # The verification subrequest.
    location = /.airi/auth {
        internal;
        proxy_pass https://id.example.com/forward-auth/nginx;
        proxy_ssl_server_name on;
        proxy_pass_request_body off;
        proxy_set_header Content-Length "";
        proxy_set_header X-Forwarded-Proto  $scheme;
        proxy_set_header X-Forwarded-Host   $http_host;
        proxy_set_header X-Forwarded-Uri    $request_uri;
        proxy_set_header X-Forwarded-Method $request_method;
    }

    # The end of the handshake: Airi sets the grant cookie and redirects back.
    location = /.airi/callback {
        proxy_pass https://id.example.com/forward-auth/verify;
        proxy_ssl_server_name on;
        proxy_pass_request_body off;
        proxy_set_header Content-Length "";
        proxy_set_header X-Forwarded-Proto  $scheme;
        proxy_set_header X-Forwarded-Host   $http_host;
        proxy_set_header X-Forwarded-Uri    $request_uri;
        proxy_set_header X-Forwarded-Method $request_method;
    }

    # 401 with a Location: send the browser to sign in, with the state cookie.
    # 401 without one: not a navigation, so answer 401.
    location @airi_signin {
        add_header Set-Cookie $airi_set_cookie always;
        add_header Cache-Control no-store always;
        if ($airi_location) {
            return 302 $airi_location;
        }
        return 401;
    }
}
```

`proxy_set_header` in a location replaces every one inherited from `server`
or `http`, so repeat any you rely on there. `add_header` skips an empty
value, so a `401` without a cookie carries no `Set-Cookie`. Any other status
from the subrequest, such as a `400` for a missing header, becomes a `500`.

## Development

[`compose.dev.yaml`](https://github.com/suitsu31-club/Airi/blob/main/compose.dev.yaml)
runs nginx with this configuration
([`docker/forward-auth/nginx.conf`](https://github.com/suitsu31-club/Airi/blob/main/docker/forward-auth/nginx.conf)) in
front of [`traefik/whoami`](https://github.com/traefik/whoami), which echoes
the request headers, so the identity headers show:

| Service | Address |
| --- | --- |
| nginx (host network) | `http://whoami.localhost:18080`, checking with `http://127.0.0.1:8000/forward-auth/nginx` |
| whoami | `127.0.0.1:18081` |

1. Run `app-server` and the dashboard on the host, as in the
   [quick start](quick-start.md); the HTTP listener is on `:8000`.
2. `docker compose -f compose.dev.yaml up -d`
3. In the admin console, create a Forward-auth application with the host
   `whoami.localhost:18080`. Its rule admits you already.
4. Open `http://whoami.localhost:18080/`. You go through sign-in on the
   dashboard and land on whoami's page, with `Remote-User` and the rest.

`*.localhost` resolves to loopback in browsers, and Chromium keeps `Secure`
cookies on it over plain http. WebKit (Safari) drops them, so the handshake
cannot finish there. `docker compose -f compose.dev.yaml down` stops the stack.

## References

- Caddy [`forward_auth`](https://caddyserver.com/docs/caddyfile/directives/forward_auth),
  [`request_header`](https://caddyserver.com/docs/caddyfile/directives/request_header),
  [`reverse_proxy` headers](https://caddyserver.com/docs/caddyfile/directives/reverse_proxy#headers),
  [directive order](https://caddyserver.com/docs/caddyfile/directives#directive-order)
- Traefik [ForwardAuth](https://doc.traefik.io/traefik/reference/routing-configuration/http/middlewares/forwardauth/)
- nginx [`ngx_http_auth_request_module`](https://nginx.org/en/docs/http/ngx_http_auth_request_module.html),
  [`proxy_set_header`](https://nginx.org/en/docs/http/ngx_http_proxy_module.html#proxy_set_header),
  [`add_header`](https://nginx.org/en/docs/http/ngx_http_headers_module.html#add_header),
  [`error_page`](https://nginx.org/en/docs/http/ngx_http_core_module.html#error_page)
