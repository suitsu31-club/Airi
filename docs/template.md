# Working from the template

A clone of Airi runs as it is. To build your own services on it you add
modules beside the core ones, and take newer versions of Airi by merging.
This guide covers what keeps that merge small.

## Core code and your code

The core modules are `base`, `mailer`, `notification`, `membership`, `auth`
and `connection`, with `bin/`, `lib/`, `proto/` of those modules, the
dashboard's existing routes, and migrations `0001`–`4999`. They change
upstream. Edit them in your clone and every later merge has to reconcile
your edit with upstream's.

Your code is new modules: a crate under `modules/`, its own `proto/<name>/`,
its own migrations and its own dashboard routes
([`add-a-module.md`](add-a-module.md)). A new module still has to be named in
a few core files, the registration files:

| File | Your lines |
|---|---|
| `Cargo.toml` | the workspace member |
| `bin/app-server/Cargo.toml`, `bin/manage-tool/Cargo.toml` | the dependency |
| `bin/app-server/src/worker/mod.rs` | the services, in `Services` and in `services()` |
| `bin/app-server/src/worker/grpc.rs` | the gRPC services |
| `bin/app-server/src/worker/consumer.rs`, `cron.rs` | the hooks and cron jobs |
| `bin/manage-tool/src/modules.rs` | `CONFIGS`, `TOPICS`, `PERMISSIONS` |
| `lib/app_protobuf/build.rs`, `lib/app_protobuf/src/lib.rs` | the proto files and their module |
| `typescript/dashboard/src/lib/components/app-sidebar.svelte` | the links |
| `typescript/dashboard/messages/*.json` | the texts |

Keep your lines together and last in each place, under a `// <module>`
comment where the file has such comments. Upstream adds its lines above
them, and git merges both without help more often than not.

## Merging upstream

Once:

```sh
git remote add upstream https://github.com/suitsu31-club/Airi.git
```

Each time:

```sh
git fetch upstream
git merge upstream/main
```

Merge; never rebase a history that is deployed. Resolve conflicts by the
kind of file:

| File | Resolution |
|---|---|
| Registration files (the table above) | keep both sides: upstream's lines, then yours |
| `Cargo.lock` | take upstream's (`git checkout --theirs Cargo.lock`), then `cargo check` adds your crates back |
| `bun.lock` | take upstream's, then `bun install` |
| `.sqlx/` | never merged by hand: resolve any conflict either way, then regenerate (below) |
| `typescript/app-protobuf/src/generated/` | never merged by hand: `bun run generate:proto` |
| `typescript/dashboard/messages/*.json` | keep both sides; a key must stay unique |
| A file of the removed example that upstream changed | delete it again: `git rm <file>` |
| Anything else in a core module | take upstream's, unless you changed it on purpose |

Upstream's registration lines for `modules/example` come back with a merge
if you removed the example and upstream changed them; remove them again as
[`add-a-module.md`](add-a-module.md#removing-the-example) lists.

After the merge:

```sh
SQLX_OFFLINE=true cargo check --workspace --all-targets   # also updates Cargo.lock
bun install && bun run generate:proto
```

then regenerate `.sqlx/` (the recipe in the README's "Testing" section; it
drops the entries of queries that are gone and adds those of new ones), run
the checks in [`AGENTS.md`](../AGENTS.md#checks), and on each database:

```sh
manage-tool migrate up
manage-tool config seed
manage-tool iggy provision
manage-tool permissions sync
```

All four change only what is missing or outdated, so they are safe to run
on every deploy.

## Migrations

All migrations are in one directory, `migrations/`, with four-digit
versions. The ranges keep upstream's numbers and yours from ever meeting:

| Versions | Whose |
|---|---|
| `0001`–`4999` | upstream |
| `5001`–`8999` | your modules |
| `9001` onwards | `modules/example` |

- Upstream migrations still apply after yours. The migrator applies every
  version a database has not applied yet, whatever its number, so an
  upstream `0031` merged after your `5001` ran is applied on the next
  `migrate up`. This is sound because an upstream migration never refers to
  your tables. Yours may refer to upstream's (a foreign key to
  `membership.member`): on a fresh database they run after every upstream
  migration, in version order.
- Never edit a migration that has been merged or applied: the migrator
  compares checksums, and `manage-tool migrate status` reports a changed one.
  Change the schema with a new pair.
- `manage-tool migrate status` lists each version as applied or pending.
- `scripts/check-migrations.sh` checks that every migration applies from
  empty and that every down migration restores the schema.
- Your tables live in a PostgreSQL schema named after your module, so
  nothing collides with a table upstream adds later.

## Extension seams

What a module of your own builds on, instead of editing a core module. Each
is used by `modules/example`.

**Lifecycle events.** `membership` publishes what happens to members,
groups, grants and invitations (`membership::events`); `auth` and
`connection` publish theirs. A hook of yours consumes them, at least once
and in order per member. A topic has one consumer in `app-server`, so your
handler joins the existing chain, through `base::hooks::Both` when the
event already has a handler. The example:
`modules/example/src/hooks/member_number.rs`.

**The permission proof.** Declare permissions in your `permissions.rs`;
`manage-tool permissions sync` stores them and gives each to its default
role, and administrators grant them like any other. A guarded operation
takes a `Guard<Object, Rule>`, which only `base::rpc::guard` in the handler
can produce, so no caller can skip the check. The example:
`modules/example/src/permissions.rs`,
`modules/example/src/services/member_number.rs` and
`modules/example/src/rpc/api/member_number.rs`.

**Notification kinds.** A notice is a type implementing `NotificationKind`
with templates per channel and locale; `Deliver` sends it to its
recipients on the channels their preferences allow, once per identity. Your
kinds live in your crate. The example:
`modules/example/src/services/member_number_issued.rs` and
`modules/example/templates/`.

**Tables keyed by member ID.** Reference `"membership"."member" ("id")` and
choose `ON DELETE CASCADE` for a member's personal data, `SET NULL` for
what the member only produced: members are purged, and your rows must
follow. The column's Rust type is `MemberId`. The example:
`migrations/9001_create_example_member_number.up.sql` and
`modules/example/src/entities/db/member_number.rs`.

**Dashboard route groups.** A page goes in `(account)` (any signed-in
member), `(admin)` (the admin console) or `(sign-in)` (no session), and
gets that group's layout and session handling. It calls your `api` service
through `locals.grpc.api(...)` with the member's own credential, so the
permission proof applies to the page as to any client. The example:
`typescript/dashboard/src/routes/(account)/account/member-number/`.
