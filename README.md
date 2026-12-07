<p align="center">
  <img src="typescript/dashboard/static/logo.svg" alt="Airi logo" width="128" height="128">
</p>

# Airi

An identity provider for clubs and small teams, and a template for building
your internal services on top of it.

Airi works two ways:

- **As a service.** An unmodified clone runs as the IdP for one organization:
  a member directory, groups and roles, sign-in, and single sign-on to your
  other applications.
- **As a template.** Write your own modules beside the core ones. They key
  their data by member ID, react to membership events, and check permissions
  with the same proof the core modules use.

> **Status:** pre-release. Milestone 0.1 is tracked in
> [#1](https://github.com/suitsu31-club/Airi/issues/1).

## Features (0.1)

- **Directory:** members with lifecycle states, nested groups, roles and
  grants with end dates, invitations, and join requests with approval.
- **Sign-in:** passkeys, password with TOTP and recovery codes, email code and
  magic link, and upstream Google, GitHub, Discord or any OIDC provider.
- **Single sign-on:** OIDC provider, [SAML 2.0](docs/saml.md), and
  [forward-auth](docs/forward-auth.md) for Caddy, Traefik and nginx.
  Per-application access rules.
- **Operations:** service accounts, outbound webhooks, an audit log, and
  notifications by email or in-app inbox. Email is optional: with no mail
  relay configured, an operator passes links on by hand.

Settings that change at run time (applications, users, groups, policies,
mail) live in the database and the admin console. Anything that changes
behaviour, such as profile fields, claims or login steps, is code: you
write a module.

## Modules

| Module | Owns |
|---|---|
| `base` | Errors, configuration, the caller and permission-proof contract |
| `mailer` | Sending rendered email through a relay |
| `notification` | Messages to a person: channels, templates, preferences, inbox |
| `membership` | Directory, groups, roles and grants, access rules, invitations |
| `auth` | Credentials, sessions, the login flow, upstream login, service accounts |
| `connection` | Application registry, OIDC, SAML, forward-auth, webhooks |
| `example` | A worked example of a module of your own: member numbers |

## Stack

Rust on [wakuwaku](https://www.wakuwaku.rs/en) (gRPC, PostgreSQL, Redis,
Apache Iggy), with a SvelteKit web front end that calls the backend over gRPC.

```
bin/          app-server (gRPC, consumer and cron workers), manage-tool (CLI)
docs/         operator guides (forward-auth, SAML)
lib/          app_protobuf: generated Rust gRPC types
modules/      one crate per module
proto/        the API definitions
migrations/   SQL migrations for every module, in order (0001, 0002, ...)
typescript/   Bun workspace: web app and the generated TypeScript client
```

## Quick start

Everything on one machine, on the throwaway services of
[`compose.test.yaml`](compose.test.yaml) (nothing persists). Needs Docker,
Rust and Bun.

```sh
docker compose -f compose.test.yaml up -d --wait

export SQLX_OFFLINE=true \
  DATABASE_URL=postgres://airi:airi@127.0.0.1:15432/airi \
  REDIS_URL=redis://127.0.0.1:16379 \
  IGGY_URL=iggy://iggy:iggy@127.0.0.1:18090 \
  EDGE_SECRET="$(openssl rand -base64 32)"
cargo build -p app-server -p manage-tool
./target/debug/manage-tool migrate up
./target/debug/manage-tool config seed
./target/debug/manage-tool iggy provision
./target/debug/manage-tool permissions sync
./target/debug/app-server &

bun install
(cd typescript/dashboard && bun --bun run dev) &

./target/debug/manage-tool admin create --username admin --display-name Admin
```

The last command creates the first administrator and prints a one-time link,
`http://localhost:5173/enrol/link/enl_…` (the default `web_origin` is the
dashboard's dev server). Open it, enrol a passkey or a password, and you are
signed in as the administrator; the admin console is at `/admin`. See
[`manage-tool`](bin/manage-tool/README.md) for each command.

## Testing

Integration tests need PostgreSQL, Redis and Iggy. [`compose.test.yaml`](compose.test.yaml)
starts throwaway ones on offset ports, so it runs beside a development stack:

```sh
docker compose -f compose.test.yaml up -d --wait

export SQLX_OFFLINE=true \
  DATABASE_URL=postgres://airi:airi@127.0.0.1:15432/airi \
  REDIS_URL=redis://127.0.0.1:16379 \
  IGGY_URL=iggy://iggy:iggy@127.0.0.1:18090
cargo run -p manage-tool -- iggy provision   # once per stack: the topics events go to
cargo test --workspace

docker compose -f compose.test.yaml down     # discards every database and topic
```

`SQLX_OFFLINE=true` keeps the `query!` macros on the committed `.sqlx/` data:
the test database starts empty, and `#[sqlx::test]` migrates a fresh database
for each test.

## Container images

[`docker/`](docker) builds two images, both distroless on Debian 13's glibc
and running as a non-root user. Build them from the repository root:

```sh
docker build -f docker/app-server.Dockerfile -t airi-app-server .
docker build -f docker/dashboard.Dockerfile -t airi-dashboard .
```

| Image | Runs | Ports |
|---|---|---|
| `airi-app-server` | `app-server`; `manage-tool` is beside it | 50051 gRPC `api`, 50052 gRPC `edge`, 8000 HTTP, 8080 health |
| `airi-dashboard` | the SvelteKit web app on Bun | 3000 (`PORT`) |

Both are configured through the environment their binaries read:
[`app-server`](bin/app-server/README.md#settings) and
[the dashboard](typescript/dashboard/README.md#environment). Run
`manage-tool` by naming it after the image:

```sh
docker run --rm -e DATABASE_URL=... airi-app-server manage-tool migrate up
```

The `edge` listener binds to loopback by default. When the dashboard runs in
another container, set `GRPC_EDGE_LISTEN=0.0.0.0:50052` on `app-server`, keep
that port off the public network, and point the dashboard's `GRPC_EDGE_URL`
and `GRPC_API_URL` at it.

## Extending

Read [`AGENTS.md`](AGENTS.md) before adding code. It describes the module
layout, the layer rules, and how modules may use each other.
[`docs/add-a-module.md`](docs/add-a-module.md) adds a module of your own step
by step, after the example in `modules/example`.

## License

[MIT](LICENSE)
