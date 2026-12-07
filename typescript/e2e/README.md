# e2e

Browser tests against a real `app-server`, the built dashboard and a real
relying party. Playwright drives Chromium; nothing is mocked.

| File | What it is |
|---|---|
| `tests/relying-party.spec.ts` | an invited member signs in to Gitea with a passkey; access follows its group membership, to the membership's end date |
| `src/stack.ts`, `src/global-setup.ts`, `src/global-teardown.ts` | the stack a run starts and stops |
| `src/pages.ts` | what a person does on the dashboard's pages |
| `src/gitea.ts`, `compose.yaml` | Gitea, the relying party |
| `conformance/seed.spec.ts`, `conformance.config.ts` | seeding for the OpenID conformance suite ([`conformance/`](../../conformance/README.md)) |

## Running it

Needs Docker, Rust, Bun, and Node 20 or later: Bun installs and starts
Playwright, whose test runner runs on Node. From the repository root:

```sh
docker compose -f compose.test.yaml up -d --wait
SQLX_OFFLINE=true cargo build -p app-server -p manage-tool
bun install
(cd typescript/dashboard && bun --bun run build)

cd typescript/e2e
bunx playwright install chromium   # once
bun run test
```

Where Playwright's own Chromium cannot run (NixOS), name a system one:
`E2E_CHROMIUM="$(command -v chromium)" bun run test`.

A failed run leaves a trace in `test-results/` (`bunx playwright show-trace
<trace.zip>`), a report in `playwright-report/`, and the servers' logs in
`.state/`.

## The stack

Each run starts from empty and runs beside a development stack:

| What | Where |
|---|---|
| Database | `airi_e2e` on `compose.test.yaml`'s PostgreSQL, dropped and created |
| Redis | database 15 of `compose.test.yaml`'s Redis, flushed |
| Iggy | a stream of its own on `compose.test.yaml`'s Iggy |
| `app-server` | gRPC `127.0.0.1:15051` (api) and `:15052` (edge), HTTP `:18000`, health `:18089` |
| Dashboard | the production build, `http://localhost:15173` |
| Gitea | `http://localhost:13000`, on the host network |

The setup stops with a message naming the build command when a binary or the
dashboard's build is missing. It never builds: a stale build is tested as it
is.

## Writing a test

- After a full page load, wait for `hydrated(page)` before using a dialog, a
  menu, a picker or a passkey button: they work once the page is hydrated
  (`html[data-hydrated]`, set by the root layout).
- Passkeys come from a virtual authenticator (`addAuthenticator`), added to
  the page before it enrols.
- Tests here must not depend on `modules/example`: they have to pass after
  it is removed.
