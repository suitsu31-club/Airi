# `app-server`

The main application server binary. It composes the business modules under
[`modules/`](../../modules) and runs them behind one or more **workers**.

## Workers

A worker is a run mode chosen at startup with `APP_MODE`. One binary, several
modes: pick the mode per deployment so each responsibility scales
independently.

| `APP_MODE`      | Responsibility                                              |
| --------------- | ----------------------------------------------------------- |
| `grpc`          | Serve each module's `rpc` services over HTTP/2 on two listeners, `api` and `edge` (see [gRPC listeners](#grpc-listeners)). |
| `http`          | Serve the public HTTP endpoints an external specification defines (OIDC, …) on `HTTP_LISTEN` (see [HTTP listener](#http-listener)). |
| `consumer`      | Drive each module's event `hooks` from Apache Iggy (one consumer per topic, explicit partition list). |
| `cron`          | Run each module's `CronJob`s in-process.                    |
| `all` (default) | All of the above in one process, for small deployments.    |

Running the same image in different modes keeps build and deployment uniform.

## Settings

Every setting is a flag or an environment variable (`app-server --help`).

| Variable | Default | Meaning |
| --- | --- | --- |
| `APP_MODE` | `all` | Workers to run (see above). |
| `DATABASE_URL` | required | PostgreSQL primary. |
| `DATABASE_READ_URL` | primary | PostgreSQL read replica for read-only handles. |
| `DATABASE_MAX_CONNECTIONS` | `10` | Connections per PostgreSQL pool. |
| `REDIS_URL` | required | Redis. |
| `IGGY_URL` | required | Iggy connection string with credentials, e.g. `iggy://iggy:iggy@127.0.0.1:8090`. |
| `IGGY_STREAM` | `airi` | Iggy stream holding every topic. |
| `CONSUMER_SHARD`, `CONSUMER_SHARDS` | `0`, `1` | Consumer replica `i` of `n` consumes the partitions whose ID modulo `n` is `i`. |
| `GRPC_API_LISTEN` | `0.0.0.0:50051` | `api` gRPC listener. |
| `GRPC_EDGE_LISTEN` | `127.0.0.1:50052` | `edge` gRPC listener. Loopback unless the web server runs elsewhere. |
| `EDGE_SECRET` | required in `grpc` and `all` | Secret the web server presents on the `edge` listener: at least 32 printable ASCII characters, e.g. `openssl rand -base64 32`. |
| `HTTP_LISTEN` | `0.0.0.0:8000` | Public HTTP listener (modes `http` and `all`). |
| `HEALTH_LISTEN` | `0.0.0.0:8080` | HTTP probes, served in every mode. |
| `SHUTDOWN_TIMEOUT_SECS` | `30` | Time the workers get to drain after SIGTERM. |
| `LOG_FORMAT` | `text` | `text` or `json`; the filter is `RUST_LOG` (default `info`). |
| `MAILER_SECRET_KEY` | unset | The key of every secret stored encrypted: 32 bytes in standard base64. Read by `mailer` for the SMTP credentials and by `auth` for the upstream providers' client secrets; without it, neither can be stored or used. |

`app-server` neither migrates the database nor creates the Iggy stream and
topics: [`manage-tool`](../manage-tool/README.md) does, before it starts. A
consumer whose topic is missing stops the startup.

## gRPC listeners

Every gRPC service has a class, visible in its proto package
(`proto/<module>/<class>/`) and its Rust module (`<module>::rpc::<class>`).
Each class has its own listener, so a deployment exposes one without the
other.

| Class | Listener | Callable by | Authentication |
| --- | --- | --- | --- |
| `api` | `GRPC_API_LISTEN` | Any authenticated caller: a member's session or a service account. | `authorization: Bearer <credential>`, a session token or a service-account secret; anything else is `UNAUTHENTICATED`. Every operation is guarded by the permission proof. |
| `edge` | `GRPC_EDGE_LISTEN` | The web server only. | `EDGE_SECRET` in the `x-edge-secret` metadata of every call; anything else is `UNAUTHENTICATED`. |

`edge` services state facts no other client may state, such as "this browser
holds this session". Keep the edge listener off the public network: it binds
to loopback by default, and the secret is required even there. When the web
server runs on another host (a serverless platform, for example), put a
TLS-terminating reverse proxy in front of the edge listener; client
certificates, if wanted, are that proxy's job.

The `api` listener is meant for the private network too. It is safe to
publish through a reverse proxy when scripts outside it need the API.

On the edge listener the web server forwards the end user in metadata:
`x-client-ip` and `x-client-user-agent`. Handlers read them with
`base::rpc::edge::client`; no other listener reads them. The web server also
forwards the end user's session token, when there is one, as
`authorization: Bearer <token>`; a call without one has no caller.

## HTTP listener

Endpoints an external specification defines (OIDC discovery, JWKS,
authorization, the upstream providers' OAuth callback `/upstream/callback`,
…) are plain HTTP handlers in a module's `rpc` layer, with no proto, served
on `HTTP_LISTEN`. Publish it on the web origin's host through a reverse
proxy, so the browser sends it the `__Host-` cookies (the session, and the
binding of an upstream sign-in to its browser). Paths are relative to the
listener root; a proxy may strip a path prefix the issuer URL carries.

The forward-auth endpoints for reverse proxies, `/forward-auth/verify`
(Caddy, Traefik) and `/forward-auth/nginx` (nginx), are served here too; see
[Forward-auth](../../docs/forward-auth.md).

The SAML endpoints, `/saml/metadata`, `/saml/sso`, `/saml/slo` and
`/saml/deliver`, are served here too; see [SAML 2.0](../../docs/saml.md).

## Health

- `GET /livez` on `HEALTH_LISTEN`: 200 while the process answers.
- `GET /readyz` on `HEALTH_LISTEN`: 200 once the workers are started and
  PostgreSQL (primary and replica), Redis and Iggy answered their last probe
  (every 5 s); 503 otherwise, and from the moment shutdown starts.
- In `grpc` and `all` modes, the overall (`""`) status of
  `grpc.health.v1.Health` on both gRPC listeners follows `/readyz`. On the
  edge listener it needs the secret, like every call there.

## Responsibilities

- Load settings and construct the shared dependencies: PostgreSQL pools and
  the Redis connection wrapped in `Db` handles, and a connected
  `Arc<IggyClient>` plus the `Publisher` for the app's Iggy stream
  (`src/dependencies.rs`).
- Register them and each module's services in a `wakuwaku::ServiceBuilder`
  (`worker::services`), and build each worker's gRPC servers
  (`compose_grpc_service`), event handlers (`iggy_consumer`) and cron jobs
  (`cron_job`) from it, one file per worker under `src/worker/`; a missing
  dependency fails to compile.
- Run the selected workers until SIGTERM or Ctrl-C, then stop the gRPC and
  HTTP servers and `shutdown()` the consumer and cron runtimes, bounded by
  `SHUTDOWN_TIMEOUT_SECS`.
- Set up logging (`src/observability.rs`) and health checks
  (`src/health_check.rs`).

## Adding a module

1. Register its services in `worker::services` and mirror them in the
   `Services` type, both in `src/worker/mod.rs`.
2. Add one registration call per component to the worker that runs it:
   `.compose_grpc_service(|s| XxxServer::new(XxxRpc::new(s.provide::<XxxService, _>().clone(), …)))`
   in `grpc.rs`, in `api_router` or `edge_router` by the service's class,
   an `iggy_consumer` chain per topic in `consumer.rs` (one consumer per
   topic: a second handler of an event joins the first through
   `base::hooks::Both`), `.cron_job` / `.compose_cron_job` in `cron.rs`.
   Public HTTP endpoints go into `router` in `http.rs`.

[`docs/add-a-module.md`](../../docs/add-a-module.md) shows each registration
for `modules/example`.

## What does *not* belong here

Business logic. The binary is wiring only: it selects a worker, builds
dependencies, and hands control to the modules. Keep domain behaviour in the
modules' `services`, `entities`, and `hooks`.
