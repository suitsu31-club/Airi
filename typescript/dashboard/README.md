# dashboard

The SvelteKit web app: sign-in, account and admin pages. Its server code calls
`app-server` over gRPC through [`grpc-client`](../grpc-client); the browser
never speaks gRPC.

## Environment

Defined in [`src/env.ts`](src/env.ts) and read from the process environment
when the server starts:

| Variable | Default | |
|---|---|---|
| `EDGE_SECRET` | (required) | the same value as `app-server`'s `EDGE_SECRET` |
| `GRPC_API_URL` | `http://127.0.0.1:50051` | `app-server`'s `api` listener |
| `GRPC_EDGE_URL` | `http://127.0.0.1:50052` | `app-server`'s `edge` listener |

### Origin

The app is served from `web_origin` in `@base/site_metadata` (default
`http://localhost:5173`), the one origin `app-server` sends browsers to and
the session cookie and passkeys are bound to. `handleSite` in
`src/hooks.server.ts` reads it from `app-server` on every request: a page
asked for on another origin moves there (308), any other request is refused
(421). Change it with `manage-tool config`.

The server takes its own origin as `https://` plus the request's `Host` (TLS
is assumed to end at a proxy), so set:

- `ORIGIN` to `web_origin`, e.g. `https://id.example.com`, when the proxy
  does not pass the browser's `Host` through, or when serving plain
  `http://`. Otherwise every request is redirected to `web_origin` and back
  in a loop, and SvelteKit's CSRF check rejects every form post.
- `ADDRESS_HEADER` (and `XFF_DEPTH`) behind a proxy, so the client address
  `app-server` receives is the browser's, not the proxy's. Without it the
  address is the socket's; no request header is trusted.

See the [adapter-bun documentation](https://svelte.dev/docs/kit/adapter-bun).

## Routes

Pages are thin adapters: decode, one RPC, encode. No sign-in or protocol rule
is written here.

| Group | Pages | Who |
|---|---|---|
| `(sign-in)` | sign-in, consent, invitations | anyone |
| `(account)` | `/account/…` | a signed-in member |
| `(admin)` | `/admin/…` | a signed-in member; each `api` call checks the permission |

`handleSession` sends a signed-out visitor of `(account)` or `(admin)` to
`/sign-in?return_to=<path>`.

Every members-only page has a sidebar in four groups: Personal (the member's
own pages), Connection (their applications, then the application, service
account, upstream, webhook and signing-key pages), Organization (members,
groups, roles, invitations, join requests) and Administration (site, mail,
sign-in, audit log). Admin pages show only when the member's permissions open
them (`RoleService/GetEffectivePermissions`, read in
`src/lib/server/shell.ts`). Pages hide what the member may not do the same
way; the `api` call is still the check. Dates in the admin console are shown
and entered in UTC. The menu at the sidebar's foot opens the member's page,
picks the colour theme (light, dark, or the system's; kept in the browser),
and signs out (`POST /sign-out`).

Lists stream in after the rest of the page, behind a skeleton
(`src/lib/components/deferred.svelte`), and a form's result pops up as a toast.

## Security

- **CSRF:** SvelteKit's origin check (on by default; production builds only)
  rejects cross-site form submissions, and the session cookie is
  `SameSite=Lax`.
- **Content security policy:** `csp` in `vite.config.ts`. Scripts only from
  the app's origin, plus SvelteKit's bootstrap script by nonce;
  `frame-ancestors 'none'`.
- **Other headers:** `handleSecurityHeaders` in `src/hooks.server.ts`.

## Developing

```sh
EDGE_SECRET=... bun --bun run dev
```

`--bun` runs Vite under Bun, the runtime production uses; without it, `bun run`
starts Vite under Node when Node is installed.

## Building

```sh
bun --bun run build
EDGE_SECRET=... ORIGIN=http://localhost:5173 PORT=5173 bun build/index.js
```

`ORIGIN` and `PORT` above match the default `web_origin`.
