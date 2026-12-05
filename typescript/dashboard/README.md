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

Behind a reverse proxy, set `ADDRESS_HEADER` (and `XFF_DEPTH`) so the client
address `app-server` receives is the browser's, not the proxy's (see the
[adapter-bun documentation](https://svelte.dev/docs/kit/adapter-bun)).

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
