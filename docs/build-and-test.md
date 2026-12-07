# Build and test

## What you need

- Docker with Compose, for the services the tests use;
- Rust (the pinned toolchain installs itself) and `protoc`;
- Bun, for everything TypeScript: never npm or pnpm;
- for the migration check, `cargo install sqlx-cli --version 0.9.0`;
- for the browser test, Node 20 or later and a Chromium;
- for this book, [mdBook](https://rust-lang.github.io/mdBook/).

## Building

```sh
SQLX_OFFLINE=true cargo build -p app-server -p manage-tool
bun install
(cd typescript/dashboard && bun --bun run build)
```

`--bun` runs the dashboard's build and dev server under Bun, the runtime
production uses. After changing `proto/`, run `bun run generate:proto`: the
generated TypeScript code is never edited by hand. The container images are
in [Deployment](deployment.md#container-images).

## Test services

Integration tests need PostgreSQL, Redis and Iggy. `compose.test.yaml`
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

`SQLX_OFFLINE=true` keeps the queries checked against the committed `.sqlx/`
data: the test database starts empty, and each database test migrates a
fresh database of its own.

## Checks

CI runs these only after a merge to `main` ([Continuous integration](ci.md)),
so run the ones your change touches before pushing, with the environment
above:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
scripts/check-migrations.sh
bun run check
```

and, after a change to `proto/` or to a query or a migration, the two
generated-code checks below.

### Generated protobuf code

```sh
bun run generate:proto
git status --short typescript/app-protobuf   # prints nothing
```

### Migrations

`scripts/check-migrations.sh` applies every migration from empty to a
scratch database of `compose.test.yaml`, and checks that every down
migration restores the schema its up migration changed.

### Offline query data

`.sqlx/` holds what the compiler knows of every query, so the workspace
builds without a database. Check that it is current against a migrated
database:

```sh
cargo run -p manage-tool -- migrate up
SQLX_OFFLINE=false cargo sqlx prepare --workspace --check -- --all-targets
```

After adding or changing a query or a migration, regenerate it from a
freshly migrated database and commit it:

```sh
docker compose -f compose.test.yaml exec -T postgres psql -U airi -d airi \
  -c 'DROP DATABASE IF EXISTS airi_sqlx WITH (FORCE)' -c 'CREATE DATABASE airi_sqlx'
DATABASE_URL=postgres://airi:airi@127.0.0.1:15432/airi_sqlx \
  cargo sqlx migrate run --source migrations --no-dotenv
SQLX_OFFLINE=false DATABASE_URL=postgres://airi:airi@127.0.0.1:15432/airi_sqlx \
  cargo sqlx prepare --workspace --no-dotenv -- --all-targets
```

This also drops the entries of queries that are gone.

## Browser test

[`typescript/e2e`](https://github.com/suitsu31-club/Airi/blob/main/typescript/e2e/README.md)
drives Chromium through a real `app-server`, the built dashboard and Gitea as
a relying party: an invited member enrols a passkey and signs in to Gitea,
and its access follows its group membership. It needs the test services, both
binaries and the dashboard's build ([Building](#building)); its setup names
whichever is missing. CI does not run it: run it by hand after a change to
the sign-in, passkey or Gitea flows.

```sh
cd typescript/e2e
bunx playwright install chromium   # once
bun run test
```

Set `E2E_CHROMIUM` to a system Chromium where Playwright's own cannot run.

## OpenID conformance

[`conformance/`](https://github.com/suitsu31-club/Airi/blob/main/conformance/README.md)
runs the OpenID Foundation conformance suite's Config OP and Basic OP plans
against the provider. Run it by hand before a release and after a change to
the OIDC endpoints: `conformance/run.sh`, or the `Conformance` workflow.
The browser test and a conformance run cannot run at once on one machine:
both use port 18089.
