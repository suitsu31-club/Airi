<p align="center">
  <img src="typescript/dashboard/static/logo.svg" alt="Airi logo" width="128" height="128">
</p>

# Airi

An identity provider for clubs and small teams, and a template for building
your internal services on top of it.

Airi works two ways:

- **As a service.** An unmodified clone runs as the IdP for one organization:
  a member directory, groups and roles, sign-in, and single sign-on to your
  other applications. Start with the [quick start](#quick-start), then
  [Deployment](docs/deployment.md).
- **As a template.** Write your own modules beside the core ones. They key
  their data by member ID, react to membership events, and check permissions
  with the same proof the core modules use. See
  [Working from the template](docs/template.md).

> **Status:** 0.1. Milestone [#1](https://github.com/suitsu31-club/Airi/issues/1) is complete; interfaces may still change before 1.0.

## Features (0.1)

<!-- ANCHOR: features -->
- **Directory:** members with lifecycle states, nested groups, roles and
  grants with end dates, invitations, and join requests with approval.
- **Sign-in:** passkeys, password with TOTP and recovery codes, email code and
  magic link, and upstream Google, GitHub, Discord or any OIDC provider.
- **Single sign-on:** OIDC provider, SAML 2.0, and forward-auth for Caddy,
  Traefik and nginx. Per-application access rules.
- **Operations:** service accounts, outbound webhooks, an audit log, and
  notifications by email or in-app inbox. Email is optional: with no mail
  relay configured, an operator passes links on by hand.

Settings that change at run time (applications, users, groups, policies,
mail) live in the database and the admin console. Anything that changes
behaviour, such as profile fields, claims or login steps, is code: you
write a module.
<!-- ANCHOR_END: features -->

## Quick start

<!-- ANCHOR: quick-start -->
Everything on one machine, on the throwaway services of `compose.test.yaml`
(nothing persists). Needs Docker, Rust, `protoc` and Bun.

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
`http://localhost:5173/enrol/link/enl_…` (the default web origin is the
dashboard's dev server). Open it, enrol a passkey or a password, and you are
signed in as the administrator; the admin console is at `/admin`.
<!-- ANCHOR_END: quick-start -->

## Documentation

[`docs/`](docs/SUMMARY.md) is a book; read it here, or rendered with
[mdBook](https://rust-lang.github.io/mdBook/): `mdbook serve --open` from the
repository root.

- **Running Airi:** [deployment](docs/deployment.md),
  [forward-auth](docs/forward-auth.md), [SAML 2.0](docs/saml.md).
- **Building on Airi:** [working from the template](docs/template.md),
  [adding a module](docs/add-a-module.md).
- **Developing Airi:** [build and test](docs/build-and-test.md),
  [continuous integration](docs/ci.md),
  [documentation](docs/documentation.md).

## License

[MIT](LICENSE)
