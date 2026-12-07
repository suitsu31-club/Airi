# Deployment

A deployment runs three programs against PostgreSQL, Redis and Apache Iggy:

| Program | Does | Reference |
|---|---|---|
| `app-server` | Runs the modules: the gRPC listeners, the public HTTP listener, the event consumers and the cron jobs. One binary; `APP_MODE` picks which of them a process runs, so each scales on its own. | [settings](https://github.com/suitsu31-club/Airi/blob/main/bin/app-server/README.md#settings) |
| `manage-tool` | Prepares the database, the settings, the event topics and the permissions, and creates the first administrator. | [commands](https://github.com/suitsu31-club/Airi/blob/main/bin/manage-tool/README.md#commands) |
| The dashboard | The web app: sign-in, account and admin pages. | [environment](https://github.com/suitsu31-club/Airi/blob/main/typescript/dashboard/README.md#environment) |

## On every deploy

Before `app-server` starts:

```sh
manage-tool migrate up
manage-tool config seed
manage-tool iggy provision
manage-tool permissions sync
```

All four change only what is missing or outdated, so they are safe to run
on every deploy. `app-server` does none of this itself, and stops at startup
when an event topic it consumes is missing.

On the first deploy, set the web origin (`manage-tool config set
@base/site_metadata …`), then run `manage-tool admin create`: nobody can sign
in to a fresh deployment until it has made the first administrator
([the first administrator](https://github.com/suitsu31-club/Airi/blob/main/bin/manage-tool/README.md#the-first-administrator)).

## Network

| Listener | Default | Exposure |
|---|---|---|
| gRPC `api` | `0.0.0.0:50051` | Any authenticated caller: members' sessions and service accounts. Private by default; safe to publish through a reverse proxy when scripts outside need the API. |
| gRPC `edge` | `127.0.0.1:50052` | The dashboard only, which presents `EDGE_SECRET`. Never public. |
| HTTP | `0.0.0.0:8000` | Public: OIDC, SAML, forward-auth and the upstream providers' callback. Publish it on the web origin's host through a reverse proxy, so browsers send it the session cookie. |
| Health | `0.0.0.0:8080` | Probes: `/livez`, `/readyz`. |

The dashboard is served from the web origin, the one origin `app-server`
sends browsers to and the session cookie and passkeys are bound to. It
shares `EDGE_SECRET` with `app-server`.

## Container images

[`docker/`](https://github.com/suitsu31-club/Airi/tree/main/docker) builds
two images, both distroless on Debian 13's glibc and running as a non-root
user. Build them from the repository root:

```sh
docker build -f docker/app-server.Dockerfile -t airi-app-server .
docker build -f docker/dashboard.Dockerfile -t airi-dashboard .
```

| Image | Runs | Ports |
|---|---|---|
| `airi-app-server` | `app-server`; `manage-tool` is beside it | 50051 gRPC `api`, 50052 gRPC `edge`, 8000 HTTP, 8080 health |
| `airi-dashboard` | the SvelteKit web app on Bun | 3000 (`PORT`) |

CI pushes both to `ghcr.io/<owner>/<repository>-app-server` and
`ghcr.io/<owner>/<repository>-dashboard`, lowercased
(`ghcr.io/suitsu31-club/airi-app-server` here):

| Pushed by | Tags |
|---|---|
| a merge to `main` | `main`, `sha-<short commit>` |
| a tag on `main` | the tag's name, `latest`; for `vX.Y.Z` also `X.Y.Z` and `X.Y` |

Both are configured through the environment their programs read (the
references above). Run `manage-tool` by naming it after the image:

```sh
docker run --rm -e DATABASE_URL=... airi-app-server manage-tool migrate up
```

The `edge` listener binds to loopback by default. When the dashboard runs in
another container, set `GRPC_EDGE_LISTEN=0.0.0.0:50052` on `app-server`, keep
that port off the public network, and point the dashboard's `GRPC_EDGE_URL`
and `GRPC_API_URL` at it.
