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

The server takes its public origin as `https://` plus the request's `Host`
(TLS is assumed to end at a proxy). SvelteKit rejects form posts whose
`Origin` is not that origin (CSRF protection), so set:

- `ORIGIN` to the public origin (`app-server`'s `web_origin`), e.g.
  `https://id.example.com`, when the proxy does not pass the browser's
  `Host` through, or when serving plain `http://` (a local production build:
  `ORIGIN=http://localhost:3000`). Otherwise every form post fails with 403.
- `ADDRESS_HEADER` (and `XFF_DEPTH`) behind a proxy, so the client address
  `app-server` receives is the browser's, not the proxy's.

See the [adapter-bun documentation](https://svelte.dev/docs/kit/adapter-bun).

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
EDGE_SECRET=... bun build/index.js
```
