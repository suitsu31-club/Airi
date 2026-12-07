# AGENTS.md

A Rust backend built on [wakuwaku](https://www.wakuwaku.rs/en), plus a Bun
workspace for the frontend. Every module looks the same, so code can be
navigated mechanically.

## Core idea

**Everything is a `Processor`**: state plus an async function.

```text
Processor = State + async fn(Input) -> Result<Output, Error>
```

Each business operation, query, event handler, and cron job is an input type
plus a `Processor` impl on a struct that owns its dependencies. Use wakuwaku's
layers built on this idea; do not invent parallel abstractions. The wakuwaku
docs at <https://www.wakuwaku.rs/en> cover the details.

## Workspace layout

```
bin/              # Rust binaries: wiring only, no business logic
  app-server/     # runs modules behind pluggable workers (gRPC, HTTP, consumer, cron)
  manage-tool/    # CLI: migrations, config seeding, admin tasks
conformance/      # the OpenID conformance suite against Airi, run by hand
docs/             # guides: adding a module, the template workflow, operators
lib/
  app_protobuf/   # generated gRPC/protobuf types + shared conversions (Rust)
modules/          # business logic, one crate per feature; `base` is the template
  example/        # a worked example of a module of your own
proto/            # protobuf definitions, the single source of truth for the API
migrations/       # SQLx migrations for every module
scripts/          # checks CI runs (migrations)
typescript/       # Bun workspace: all TypeScript packages
  app-protobuf/   # generated gRPC/protobuf TypeScript code (shared)
  dashboard/      # the SvelteKit web app
  grpc-client/    # the web server's gRPC connection to app-server
  e2e/            # browser tests (Playwright) against a real stack
```

- Binary crates live under `bin/`, never at the repository root.
- Inside a module: `rpc → services → entities/events/config`.
- Across modules, a layer uses only the **same layer** of another module
  (`services` ↔ `services`, `entities/db` ↔ `entities/db`, cross-module
  foreign keys allowed). Calls between two modules go one way only: if module
  A calls a `Processor` of module B, nothing in B calls back into A, including
  through a trait or generic parameter that `app-server` injects. `hooks` may
  consume any module's `events`; events are the only asynchronous channel
  between modules. `base` is usable from every layer and depends on no
  feature module.
- Keep the crate-level `clippy::unwrap_used`, `expect_used`, and `panic`
  denies. No panics on the request path.
- Permission checks (`lib/rebac`): a guarded service operation takes
  `Proven<Action<O>, Can<P, O, R>>`; the `rpc` handler reads the `Caller`
  (`base::rpc::caller`), proves the rule, then calls the service. Only the
  authentication path mints a `Caller`: `clippy.toml` disallows
  `rebac::Caller::new` elsewhere (tests mark it `#[allow]`).
- gRPC services have two classes, each on its own listener: `api`
  (`proto/<module>/api/`, `rpc::api`) for any authenticated caller, guarded
  by the permission proof, and `edge` (`proto/<module>/edge/`, `rpc::edge`)
  for the web server only, which presents `EDGE_SECRET`
  (`base::rpc::edge`). Never mount an `edge` service on the api listener.
- Never hand-edit generated code. After changing `proto/`, register new files
  in `app_protobuf`'s `build.rs` and run `bun run generate:proto`.

Check the `write-wakuwaku-module` skill when you write or change code in a
module, the `write-and-test-sql` skill when you need to do something with
SQL (queries, migrations, or their tests), and the `add-postgre-entity` skill
when you add or change a table and its entity.

## Modules

- The core modules are changed upstream only: `base` and `mailer` (common),
  `notification`, `membership`, `auth` and `connection` (Airi). Code of your
  own goes in new modules beside them, as `modules/example` does;
  [`docs/add-a-module.md`](docs/add-a-module.md) has the steps, and
  [`docs/template.md`](docs/template.md) the upstream merge.
- Dependencies, each arrow reading "depends on":

  ```text
  connection   → auth → membership → base
  connection   → membership
  notification → connection, auth, membership, mailer
  mailer       → base
  ```

  A module of your own may use any core module's `services` and `events`,
  and sends its notices through `notification`'s `Deliver<K>`. Nothing a
  module depends on depends back on it.
- Extension seams, which a module of your own uses instead of editing a core
  module:
  - lifecycle events (`membership::events`, also `auth::events` and
    `connection::events`), consumed in `hooks`;
  - the permission proof: permissions of your own in `permissions.rs`,
    proven in the handler with `base::rpc::guard`;
  - notification kinds of your own, on the existing channels;
  - tables of your own keyed by member ID, with a foreign key to
    `membership.member`;
  - dashboard pages in the route groups `(account)`, `(admin)` and
    `(sign-in)`.
- Migrations: one `migrations/` directory, four-digit versions. Upstream
  uses `0001`–`4999`, your own modules `5001`–`8999`, the example `9001`
  onwards. Up is lossless, down may be lossy; a merged migration is never
  edited.

## Checks

CI (`.github/workflows/backend.yml` and `frontend.yml`) runs these after a
merge to `main`, not on pull requests; run the ones your change touches before
pushing. The README's "Testing" section has their environment.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
scripts/check-migrations.sh
cargo sqlx prepare --workspace --check -- --all-targets
bun run check
```

CI does not run the browser test; run it by hand when your change touches
what it drives (sign-in, passkeys, the Gitea relying party):

```sh
(cd typescript/e2e && bun run test)
```

## Test guideline

- Prefer unit tests over integration tests.
- Test small units. Prove large parts correct by construction with traits
  and/or `wakuwaku::proof` (`Proven<T, P>`), then test the unit that grants the
  proof, not every caller that relies on it.
- Don't test code whose correctness is evident from its semantics: plain
  delegation, wiring, field mapping, derived impls.
- Don't test simple SQL (defined in the `write-and-test-sql` skill).

## Frontend / TypeScript

- All TypeScript lives under `typescript/` as one Bun workspace. Use Bun for
  everything (install, scripts, running), never npm or pnpm, and never create
  standalone projects.
- `typescript/app-protobuf` holds only the code generated from `proto/` into
  `src/generated/` (rewritten on every run). Packages depend on it with
  `"app-protobuf": "workspace:*"` and import by subpath mirroring the proto
  tree (`import { GreeterDefinition } from "app-protobuf/sample/hello";`);
  they never run protoc themselves.
- Shared TypeScript (clients, helpers) goes in its own workspace package, so
  each concern has one home.
